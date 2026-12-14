using System.Collections.Concurrent;
using System.Globalization;
using System.IO;
using System.Speech.AudioFormat;
using System.Speech.Recognition;
using NAudio.Wave;
using NAudio.Wave.SampleProviders;

// Each recognizer is local SAPI dictation. Only meetings with computer audio
// enabled start a second recognizer, attached to the default render endpoint.
internal sealed class SpeechSession : IDisposable
{
    readonly long id;
    readonly bool recording;
    readonly Action completed;
    readonly SpeechRecognitionEngine mic;
    SpeechRecognitionEngine? remote;
    LoopbackStream? loopback;
    string committed = "", interim = "";
    bool disposed;

    public SpeechSession(long id, string locale, bool recording, bool computerAudio, Action completed)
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
            mic.SetInputToDefaultAudioDevice();
            if (computerAudio && recording)
            {
                remote = Recognizer(info, true);
                loopback = new LoopbackStream();
                remote.SetInputToAudioStream(loopback, new SpeechAudioFormatInfo(16000, AudioBitsPerSample.Sixteen, AudioChannel.Mono));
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
        engine.RecognizeCompleted += (_, e) =>
        {
            if (disposed || e.Cancelled) return;
            if (e.Error != null || recording) Emit("error", e.Error?.Message ?? "Windows audio capture stopped.");
            else Emit("final", (committed + " " + interim).Trim());
            completed();
        };
        return engine;
    }

    public void Finish() => mic.RecognizeAsyncStop();
    public void Dispose()
    {
        disposed = true;
        loopback?.Dispose();
        remote?.Dispose();
        mic.Dispose();
    }
}

// WASAPI supplies interleaved samples at the device rate. Downmix and
// resample to 16 kHz mono PCM. A temporary gap must not look like EOF to SAPI.
internal sealed class LoopbackStream : Stream
{
    readonly WasapiLoopbackCapture capture = new();
    readonly BlockingCollection<byte[]> blocks = new(64);
    byte[] current = [];
    int offset;
    public LoopbackStream()
    {
        var input = new BufferedWaveProvider(capture.WaveFormat) { ReadFully = false };
        ISampleProvider source = input.ToSampleProvider();
        if (source.WaveFormat.Channels > 1)
        {
            var mixer = new MultiplexingSampleProvider([source], 2);
            source = new StereoToMonoSampleProvider(mixer);
        }
        var output = new SampleToWaveProvider16(new WdlResamplingSampleProvider(source, 16000));
        capture.DataAvailable += (_, e) =>
        {
            input.AddSamples(e.Buffer, 0, e.BytesRecorded);
            var buffer = new byte[8192];
            int n;
            while ((n = output.Read(buffer, 0, buffer.Length)) > 0)
            {
                try { blocks.TryAdd(buffer[..n]); }
                catch (InvalidOperationException) { break; }
            }
        };
        capture.RecordingStopped += (_, _) => blocks.CompleteAdding();
        capture.StartRecording();
    }
    public override int Read(byte[] buffer, int index, int count)
    {
        if (count == 0) return 0;
        if (offset == current.Length)
        {
            if (!blocks.TryTake(out var next, Timeout.Infinite)) return 0;
            current = next;
            offset = 0;
        }
        int n = Math.Min(count, current.Length - offset);
        Array.Copy(current, offset, buffer, index, n);
        offset += n;
        return n;
    }
    protected override void Dispose(bool disposing)
    {
        if (disposing) { blocks.CompleteAdding(); capture.Dispose(); }
        base.Dispose(disposing);
    }
    public override bool CanRead => true;
    public override bool CanSeek => false;
    public override bool CanWrite => false;
    public override long Length => throw new NotSupportedException();
    public override long Position { get => throw new NotSupportedException(); set => throw new NotSupportedException(); }
    public override void Flush() { }
    public override long Seek(long offset, SeekOrigin origin) => throw new NotSupportedException();
    public override void SetLength(long value) => throw new NotSupportedException();
    public override void Write(byte[] buffer, int offset, int count) => throw new NotSupportedException();
}
