using System.Threading;

using Horizon.Audio;
using Horizon.Engine;

namespace Hex.Shell;

/// <summary>Short subtle acoustic cues played when optional interface sounds are enabled.</summary>
public enum HexAcousticKind
{
    /// <summary>Soft crystalline chime when a background activity completes successfully.</summary>
    Success,

    /// <summary>Muted low wooden tap when an activity fails or an invalid action occurs.</summary>
    Error,

    /// <summary>Quiet crisp tap when crossing a tactile detent or toggling interface sounds on.</summary>
    Detent
}

/// <summary>
/// Optional synthesized micro-acoustics for Hex UI feedback. Disabled by default; lazily synthesizes short
/// stereo PCM impulses on first audible use and safely no-ops when disabled or when audio is unavailable.
/// </summary>
public static class HexAcoustics
{
    private const int SAMPLE_RATE = 48000;
    private const float VOLUME = 0.12f;

    private static readonly Lock Gate = new();
    private static Sound? successSound;
    private static Sound? errorSound;
    private static Sound? detentSound;

    /// <summary>Whether subtle synthesized interface sounds are enabled. Defaults to false.</summary>
    public static bool Enabled { get; set; }

    /// <summary>Plays a quiet micro-acoustic cue when <see cref="Enabled"/> is true and the audio mixer is available.</summary>
    public static void Play(HexAcousticKind kind)
    {
        if (!Enabled)
            return;

        AudioMixer? mixer = GameEngine.Instance?.Audio?.Mixer;
        if (mixer is null)
            return;

        Sound sound = SoundFor(kind);
        mixer.Play(sound, AudioBus.Interface, VOLUME);
    }

    private static Sound SoundFor(HexAcousticKind kind)
    {
        Sound? existing = kind switch
        {
            HexAcousticKind.Success => Volatile.Read(ref successSound),
            HexAcousticKind.Error => Volatile.Read(ref errorSound),
            _ => Volatile.Read(ref detentSound)
        };
        if (existing is not null)
            return existing;

        lock (Gate)
        {
            return kind switch
            {
                HexAcousticKind.Success => successSound ??= SynthesizeSuccess(),
                HexAcousticKind.Error => errorSound ??= SynthesizeError(),
                _ => detentSound ??= SynthesizeDetent()
            };
        }
    }

    // 16 ms soft crystalline two-harmonic chime with slight stereo shimmer.
    private static Sound SynthesizeSuccess()
    {
        const int frames = SAMPLE_RATE * 16 / 1000;
        var samples = new short[frames * 2];
        const float attackSeconds = 0.0015f;
        const float f1 = 1318.5f;
        const float f2 = 1975.5f;

        for (int i = 0; i < frames; i++)
        {
            float t = i / (float)SAMPLE_RATE;
            float env = Envelope(t, frames / (float)SAMPLE_RATE, attackSeconds, 260.0f);
            float baseTone = MathF.Sin(MathF.Tau * f1 * t) * 0.65f;
            float left = (baseTone + MathF.Sin(MathF.Tau * f2 * t) * 0.35f) * env;
            float right = (baseTone + MathF.Sin(MathF.Tau * (f2 + 6.0f) * t) * 0.35f) * env;
            samples[i * 2] = Sound.ToSample(left);
            samples[i * 2 + 1] = Sound.ToSample(right);
        }

        return new Sound(samples, SAMPLE_RATE, "hex_acoustic_success") { MaxPlaying = 2 };
    }

    // 18 ms muted low wooden tap.
    private static Sound SynthesizeError()
    {
        const int frames = SAMPLE_RATE * 18 / 1000;
        var samples = new short[frames * 2];
        const float attackSeconds = 0.001f;
        const float f1 = 185.0f;
        const float f2 = 292.0f;

        for (int i = 0; i < frames; i++)
        {
            float t = i / (float)SAMPLE_RATE;
            float env = Envelope(t, frames / (float)SAMPLE_RATE, attackSeconds, 220.0f);
            float body = MathF.Sin(MathF.Tau * f1 * t) * 0.72f + MathF.Sin(MathF.Tau * f2 * t) * 0.28f;
            short sample = Sound.ToSample(body * env);
            samples[i * 2] = sample;
            samples[i * 2 + 1] = sample;
        }

        return new Sound(samples, SAMPLE_RATE, "hex_acoustic_error") { MaxPlaying = 2 };
    }

    // 9 ms crisp low-level detent tap.
    private static Sound SynthesizeDetent()
    {
        const int frames = SAMPLE_RATE * 9 / 1000;
        var samples = new short[frames * 2];
        const float attackSeconds = 0.0008f;
        const float f1 = 580.0f;
        const float f2 = 1160.0f;

        for (int i = 0; i < frames; i++)
        {
            float t = i / (float)SAMPLE_RATE;
            float env = Envelope(t, frames / (float)SAMPLE_RATE, attackSeconds, 460.0f);
            float body = MathF.Sin(MathF.Tau * f1 * t) * 0.65f + MathF.Sin(MathF.Tau * f2 * t) * 0.35f;
            short sample = Sound.ToSample(body * env);
            samples[i * 2] = sample;
            samples[i * 2 + 1] = sample;
        }

        return new Sound(samples, SAMPLE_RATE, "hex_acoustic_detent") { MaxPlaying = 2 };
    }

    private static float Envelope(float t, float duration, float attack, float decayRate)
    {
        float rise = t < attack ? t / attack : 1.0f;
        float tail = MathF.Max(0.0f, 1.0f - MathF.Max(0.0f, t - (duration - 0.002f)) / 0.002f);
        return rise * MathF.Exp(-t * decayRate) * tail;
    }
}
