using NAudio.Wave;

// Some USB devices and VM inputs present one live channel and one digital
// zero. Give the live channel full weight, without amplifying real stereo.
internal sealed class MicrophoneMono(ISampleProvider stereo) : ISampleProvider
{
    readonly ISampleProvider source = stereo;
    float[] buffer = [];
    public WaveFormat WaveFormat { get; } = WaveFormat.CreateIeeeFloatWaveFormat(stereo.WaveFormat.SampleRate, 1);

    public int Read(float[] destination, int offset, int count)
    {
        if (buffer.Length < count * 2) buffer = new float[count * 2];
        int frames = source.Read(buffer, 0, count * 2) / 2;
        bool left = false, right = false;
        for (int i = 0; i < frames && !(left && right); i++)
        {
            left |= buffer[2 * i] != 0;
            right |= buffer[2 * i + 1] != 0;
        }
        float scale = left && right ? 0.5f : 1f;
        for (int i = 0; i < frames; i++)
            destination[offset + i] = (buffer[2 * i] + buffer[2 * i + 1]) * scale;
        return frames;
    }
}
