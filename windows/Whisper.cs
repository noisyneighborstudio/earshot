using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using NAudio.Wave;

internal static class Whisper
{
    // The companion can be x64 under emulation. Run inference on the host ISA.
    static readonly string DirectoryPath = Path.Combine(AppContext.BaseDirectory, "whisper");
    static readonly string Binary = Path.Combine(DirectoryPath,
        RuntimeInformation.OSArchitecture == Architecture.Arm64 ? "arm64" : "x64", "whisper-cli.exe");
    static readonly string Model = Path.Combine(DirectoryPath, "ggml-base.en-q5_1.bin");
    public static bool Available => File.Exists(Binary) && File.Exists(Model);

    // Send the utterance over a private pipe. Neither the audio nor the
    // transcript is written to disk or included on the process command line.
    public static async Task<string?> Transcribe(byte[] pcm, CancellationToken cancel)
    {
        if (pcm.Length < 6400 || !Available) return null;
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        timeout.CancelAfter(TimeSpan.FromSeconds(Math.Clamp(pcm.Length / 16000, 15, 120)));
        using var process = new Process();
        var start = process.StartInfo;
        start.FileName = Binary;
        start.WorkingDirectory = Path.GetDirectoryName(Binary)!;
        start.UseShellExecute = false;
        start.CreateNoWindow = true;
        start.RedirectStandardInput = start.RedirectStandardOutput = start.RedirectStandardError = true;
        start.StandardOutputEncoding = Encoding.UTF8;
        string[] args = ["-m", Model, "-t", "4", "-nt", "-np", "-nf", "-ng", "-bs", "1",
                         "--prompt", "Earshot, Codex, Claude.", "-otxt", "-of", "-", "-f", "-"];
        foreach (var arg in args) start.ArgumentList.Add(arg);
        try
        {
            cancel.ThrowIfCancellationRequested();
            process.Start();
            using var registration = timeout.Token.Register(() =>
            {
                try { if (!process.HasExited) process.Kill(); }
                catch (Exception e) when (e is InvalidOperationException or Win32Exception) { }
            });
            var stdout = process.StandardOutput.ReadToEndAsync();
            var stderr = process.StandardError.ReadToEndAsync();
            using var wav = new MemoryStream(pcm.Length + 128);
            using (var writer = new WaveFileWriter(wav, new WaveFormat(16000, 16, 1)))
                writer.Write(pcm, 0, pcm.Length);
            await using (var input = process.StandardInput.BaseStream)
                await input.WriteAsync(wav.ToArray(), timeout.Token);
            await process.WaitForExitAsync(timeout.Token);
            await stderr;
            var text = (await stdout).Trim();
            return process.ExitCode == 0 && text.Length != 0 ? text : null;
        }
        catch (Exception e) when (e is Win32Exception or IOException or OperationCanceledException)
        {
            // The provisional Windows result is still useful on a slow machine
            // or if the native runtime could not be loaded.
            return null;
        }
    }
}
