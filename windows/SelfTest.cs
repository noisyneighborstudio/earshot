using System.IO;
using System.Text.Json;
using System.Windows.Media;
using System.Windows.Media.Imaging;

internal static partial class Program
{
    // Exercise the real transparent windows without installing a keyboard hook,
    // starting audio capture, or using the clipboard.
    static int SelfTest(string? shots)
    {
        Execute(JsonSerializer.Deserialize<JsonElement>("""["configure","rightOption",true]"""));
        if (trigger != Keys.F9 || !escape) return 1;
        var inputs = Characters("Å🚀");
        if (inputs.Length != 6 || inputs[1].Flags != 6 || inputs[4].Unicode != 0xde80) return 2;
        if (shots != null) Directory.CreateDirectory(shots);
        var bars = new double[] { .35, .65, 1, .65, .35 };
        JsonElement State(object state) => JsonSerializer.SerializeToElement(state, json);

        pill.UpdatePill(State(new { visible = true, mode = "recording", title = "Voice note", elapsed = "00:35", detail = "Mic only", isNote = true, dock = "bottom", bars }));
        if (!pill.IsVisible || overlay.IsVisible || !pill.CheckFrame(460, 48, 24, "recording", shots)) return 3;
        pill.UpdatePill(State(new { visible = true, mode = "callPrompt", callPlatform = "Teams", dock = "top", bars }));
        if (!pill.CheckFrame(460, 48, 24, "call", shots)) return 4;
        pill.UpdatePill(State(new { visible = true, mode = "recording", title = "Weekly check-in", elapsed = "02:45", detail = "Maya speaking", dock = "right", bars }));
        if (!pill.CheckFrame(240, 108, 20, "side", shots)) return 5;
        pill.Hide();
        overlay.UpdateOverlay(State(new { visible = true, phase = "listening", partial = "Schedule a follow-up on Thursday.", bars }));
        if (!overlay.CheckFrame(null, 44, 22, "dictation", shots)) return 6;
        overlay.UpdateOverlay(State(new { visible = true, phase = "handsFree", hotkeyShort = "F8", bars }));
        if (!overlay.CheckFrame(null, 44, 22, "handsfree", shots)) return 7;
        overlay.UpdateOverlay(State(new { visible = true, phase = "listening", isCommand = true, partial = "Open my notes and add a reminder to send the updated project plan to Maya before the meeting on Thursday.", bars }));
        if (!overlay.CheckFrame(480, null, 22, "expanded", shots)) return 8;
        overlay.Hide();
        if (Directory.Exists(Path.Combine(AppContext.BaseDirectory, "whisper")) && !Whisper.Available) return 9;
        if (!CheckMicrophoneMix()) return 10;
        return 0;
    }

    static bool CheckMicrophoneMix()
    {
        // Successive stereo blocks: left only, right only, real stereo, silence.
        float[] pairs = [.5f, 0, -.25f, 0, 0, .75f, 0, -.5f, .5f, .25f, -.25f, .75f, 0, 0, 0, 0];
        var bytes = System.Runtime.InteropServices.MemoryMarshal.AsBytes(pairs.AsSpan()).ToArray();
        using var stream = new NAudio.Wave.RawSourceWaveStream(new MemoryStream(bytes),
            NAudio.Wave.WaveFormat.CreateIeeeFloatWaveFormat(44100, 2));
        var source = new MicrophoneMono(new NAudio.Wave.SampleProviders.WaveToSampleProvider(stream));
        float[] result = new float[8];
        for (int offset = 0; offset < result.Length; offset += 2)
            if (source.Read(result, offset, 2) != 2) return false;
        return source.Read(result, 0, 1) == 0 &&
            result.SequenceEqual(new float[] { .5f, -.25f, .75f, -.5f, .375f, .25f, 0, 0 });
    }
}

internal partial class Hud
{
    internal bool CheckFrame(int? width, int? height, int radius, string name, string? shots)
    {
        // Freeze the entrance at its final size for a deterministic layout check.
        Pop.BeginAnimation(ScaleTransform.ScaleXProperty, null);
        Pop.BeginAnimation(ScaleTransform.ScaleYProperty, null);
        UpdateLayout();
        if (!AllowsTransparency || ShowActivated || Plate.CornerRadius.TopLeft != radius ||
            (width.HasValue && Math.Abs(Plate.ActualWidth - width.Value) > 1) ||
            (height.HasValue ? Math.Abs(Plate.ActualHeight - height.Value) > 1 : Plate.ActualHeight <= 44)) return false;
        if (shots != null)
        {
            var bitmap = new RenderTargetBitmap((int)ActualWidth * 2, (int)ActualHeight * 2, 192, 192, PixelFormats.Pbgra32);
            bitmap.Render(this);
            var png = new PngBitmapEncoder();
            png.Frames.Add(BitmapFrame.Create(bitmap));
            using var file = File.Create(Path.Combine(shots, name + ".png"));
            png.Save(file);
        }
        return true;
    }
}
