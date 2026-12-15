using System.Collections.Concurrent;
using System.Globalization;
using System.IO;
using System.Speech.AudioFormat;
using System.Speech.Recognition;
using NAudio.Wave;
using NAudio.Wave.SampleProviders;

// SAPI supplies live hypotheses and continuous meeting segments. For English
// dictation, give Whisper the same microphone samples for a final pass.
internal sealed class SpeechSession : IDisposable
{
    readonly long id;
    readonly bool recording;
    readonly Action completed;
    readonly SpeechRecognitionEngine mic;
    SpeechRecognitionEngine? remote;
    PcmStream? loopback, microphone;
    readonly CancellationTokenSource cancel = new();
    string committed = "", interim = "";
    volatile bool disposed;
    bool finishing;

    public SpeechSession(long id, string locale, bool recording, bool computerAudio, bool useWhisper, Action completed)
    {
        this.id = id;
        this.recording = recording;
        this.completed = completed;
        var culture = string.IsNullOrWhiteSpace(locale) ? CultureInfo.CurrentUICulture : CultureInfo.GetCultureInfo(locale.Replace('_', '-'));
        var installed = SpeechRecognitionEngine.InstalledRecognizers();
        var info = installed.FirstOrDefault(r => r.Culture.Equals(culture))
            ?? throw new InvalidOperationException($"Install the {culture.DisplayName} speech pack in Windows Language settings.");
        mic = Recognizer(info, false);
        try
        {
            mic.AudioLevelUpdated += (_, e) => Emit("level", e.AudioLevel / 100.0);
            bool refine = !computerAudio && useWhisper && culture.TwoLetterISOLanguageName == "en" && Whisper.Available;
            try
            {
                // Use the same normalized input for dictation and the near side of
                // a meeting, but only retain samples for the Whisper final pass.
                using var device = NAudio.CoreAudioApi.WasapiCapture.GetDefaultCaptureDevice();
                var capture = new NAudio.CoreAudioApi.WasapiCapture(device, useEventSync: true, audioBufferMillisecondsLength: 200);
                microphone = new PcmStream(capture, retain: refine);
                mic.SetInputToAudioStream(microphone, PcmStream.Format);
            }
            catch
            {
                microphone?.Dispose();
                microphone = null;
                mic.SetInputToDefaultAudioDevice();
            }
            if (computerAudio && recording)
            {
                remote = Recognizer(info, true);
                loopback = new PcmStream(new WasapiLoopbackCapture());
                remote.SetInputToAudioStream(loopback, PcmStream.Format);
                remote.RecognizeAsync(RecognizeMode.Multiple);
            }
            mic.RecognizeAsync(RecognizeMode.Multiple);
        }
        catch { Dispose(); throw; }
    }

    void Emit(string kind, object value)
    {
        if (!disposed) Program.Send("speech", id, kind, value);
    }

    SpeechRecognitionEngine Recognizer(RecognizerInfo info, bool other)
    {
        var engine = new SpeechRecognitionEngine(info);
        try { engine.LoadGrammar(new DictationGrammar()); }
        catch { engine.Dispose(); throw; }
        engine.SpeechHypothesized += (_, e) =>
        {
            if (!recording) interim = e.Result.Text;
            Emit(other ? "otherPartial" : "partial", recording ? e.Result.Text : (committed + " " + interim).Trim());
        };
        engine.SpeechRecognized += (_, e) =>
        {
            if (recording) Emit(other ? "otherFinal" : "segment", e.Result.Text);
            else
            {
                committed = (committed + " " + e.Result.Text).Trim();
                interim = "";
                Emit("partial", committed);
            }
        };
        engine.RecognizeCompleted += async (_, e) =>
        {
            if (disposed || (e.Cancelled && !finishing)) return;
            if (recording && finishing && !other)
            {
                // The main process requests this only for a mic-only note with
                // live speech. An empty reply preserves the original segments.
                var pcm = microphone?.Samples();
                var lines = pcm == null ? null : await Whisper.TranscribeNote(pcm, cancel.Token);
                if (disposed) return;
                Emit("note", (object?)lines ?? Array.Empty<object>());
            }
            else if (e.Error != null || recording) Emit("error", e.Error?.Message ?? "Windows audio capture stopped.");
            else
            {
                string preview = (committed + " " + interim).Trim();
                // Require speech evidence before asking a generative recognizer
                // for text, particularly when the hotkey was pressed in silence.
                var pcm = preview.Length > 0 ? microphone?.Samples() : null;
                var result = pcm == null ? null : await Whisper.Transcribe(pcm, cancel.Token);
                if (disposed) return;
                Emit("final", result ?? preview);
            }
            completed();
        };
        return engine;
    }

    public void Finish()
    {
        finishing = true;
        // The stream drains its queued samples, then signals end of input to SAPI.
        if (microphone != null) microphone.Finish();
        else mic.RecognizeAsyncStop();
    }
    public void Dispose()
    {
        if (disposed) return;
        disposed = true;
        cancel.Cancel();
        cancel.Dispose();
        microphone?.Dispose();
        loopback?.Dispose();
        remote?.Dispose();
        mic.Dispose();
    }
}

// WASAPI supplies interleaved samples at the device rate. Downmix and
// resample to 16 kHz mono PCM. A temporary gap must not look like EOF to SAPI.
internal sealed class PcmStream : Stream
{
    public static SpeechAudioFormatInfo Format => new(16000, AudioBitsPerSample.Sixteen, AudioChannel.Mono);
    readonly IWaveIn capture;
    // Bound memory for long hands-free sessions. Above five minutes retain
    // the complete SAPI transcript instead of transcribing a truncated clip.
    const int MaxBytes = 5 * 60 * 16000 * 2;
    MemoryStream? samples;
    bool closed;
    // Event-driven WASAPI normally delivers 10 ms packets. Permit brief
    // scheduling stalls without dropping samples from the speech preview.
    readonly BlockingCollection<byte[]> blocks = new(256);
    byte[] current = [];
    int offset;
    public byte[]? Samples() => samples?.ToArray();
    public void Finish() => capture.StopRecording();

    public PcmStream(IWaveIn device, bool retain = false)
    {
        capture = device;
        if (retain) samples = new MemoryStream();
        try { Start(); }
        catch { Dispose(); throw; }
    }

    void Start()
    {
        var input = new BufferedWaveProvider(capture.WaveFormat) { ReadFully = false };
        ISampleProvider source = input.ToSampleProvider();
        if (source.WaveFormat.Channels > 1)
        {
            var mixer = new MultiplexingSampleProvider([source], 2);
            source = capture is WasapiLoopbackCapture
                ? new StereoToMonoSampleProvider(mixer)
                : new MicrophoneMono(mixer);
        }
        var output = new SampleToWaveProvider16(new WdlResamplingSampleProvider(source, 16000));
        var buffer = new byte[8192];
        capture.DataAvailable += (_, e) =>
        {
            input.AddSamples(e.Buffer, 0, e.BytesRecorded);
            int n;
            while ((n = output.Read(buffer, 0, buffer.Length)) > 0)
            {
                if (samples != null)
                {
                    if (samples.Length + n <= MaxBytes) samples.Write(buffer, 0, n);
                    else { samples.Dispose(); samples = null; }
                }
                try { blocks.TryAdd(buffer[..n]); }
                catch (InvalidOperationException) { break; }
            }
        };
        capture.RecordingStopped += (_, _) => blocks.CompleteAdding();
        capture.StartRecording();
    }
    // System.Speech wraps the input in an IStream. It queries Length and
    // Position even on a non-seekable stream, and a short read signals EOF.
    long position;
    public override int Read(byte[] buffer, int index, int count)
    {
        int total = 0;
        while (total < count)
        {
            if (offset == current.Length)
            {
                if (!blocks.TryTake(out var next, Timeout.Infinite)) break;
                current = next;
                offset = 0;
            }
            int n = Math.Min(count - total, current.Length - offset);
            Array.Copy(current, offset, buffer, index + total, n);
            offset += n;
            total += n;
        }
        position += total;
        return total;
    }
    protected override void Dispose(bool disposing)
    {
        if (disposing && !closed)
        {
            closed = true;
            blocks.CompleteAdding();
            capture.Dispose();
        }
        base.Dispose(disposing);
    }
    public override bool CanRead => true;
    public override bool CanSeek => false;
    public override bool CanWrite => false;
    public override long Length => long.MaxValue;
    public override long Position { get => position; set => throw new NotSupportedException(); }
    public override void Flush() { }
    public override long Seek(long offset, SeekOrigin origin) =>
        (origin == SeekOrigin.Current && offset == 0) || (origin == SeekOrigin.Begin && offset == position)
            ? position : throw new NotSupportedException();
    public override void SetLength(long value) => throw new NotSupportedException();
    public override void Write(byte[] buffer, int offset, int count) => throw new NotSupportedException();
}
