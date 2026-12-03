using System.Buffers.Binary;
using System.Numerics;
using System.Text;

using Hex.Core;
using Hex.Dawn;
using Hex.Shell;

namespace Hex.Tests;

public class HexHdrTests
{
    [Theory]
    [InlineData("acrylic", false, true, "Material", 1.0f)]
    [InlineData("solid", true, true, "Battery", 1.0f)]
    [InlineData("solid", true, false, "None", 2.5f)]
    public void RuntimeHeadroomUsesResolvedPolicy(string material, bool battery, bool reduceOnBattery,
        string reason, float expected)
    {
        var settings = new HexSettings(null) { Material = material, ReduceOnBattery = reduceOnBattery };
        var environment = new HexAppearanceEnvironment(Windows: true, WindowsBuild: 22621, HdrDisplay: true, OnBattery: battery);
        var state = HexAppearanceState.Resolve(settings, environment);

        Assert.Equal(reason, state.HdrReason.ToString());
        Assert.Equal(expected, DawnScene.TargetHdrHeadroom(state, 2.5f, 3.0f));
    }

    [Fact]
    public void Hdr_settings_defaults_and_serialization_round_trip()
    {
        var defaults = new HexSettings(null);
        Assert.Equal("auto", defaults.Hdr);
        Assert.Equal(2.5f, defaults.HdrHeadroomCap);
        Assert.True(defaults.ReduceOnBattery);

        string folder = Path.Combine(Path.GetTempPath(), "hex-hdr-settings-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(folder);
        try
        {
            string file = Path.Combine(folder, "settings.hor");
            var saved = new HexSettings(file)
            {
                Hdr = "off",
                HdrSimulate = true,
                HdrHeadroomCap = 3.25f,
                ReduceOnBattery = false
            };
            Assert.Null(saved.Save());

            var restored = new HexSettings(file);
            Assert.Equal("off", restored.Hdr);
            Assert.True(restored.HdrSimulate);
            Assert.Equal(3.25f, restored.HdrHeadroomCap, precision: 3);
            Assert.False(restored.ReduceOnBattery);

            string text = File.ReadAllText(file);
            Assert.Contains("hdr: \"off\"", text);
            Assert.Contains("hdr_simulate: true", text);
            Assert.Contains("hdr_headroom_cap", text);
            Assert.Contains("reduce_on_battery: false", text);
            Assert.DoesNotContain("hdr_mode", text);
            Assert.DoesNotContain("hdr_battery_sdr", text);
        }
        finally
        {
            Directory.Delete(folder, recursive: true);
        }
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void Radiance_hdr_rgbe_decode_recovers_linear_float_above_one(bool useRle)
    {
        const int width = 12;
        const int height = 4;
        var source = new float[width * height * 4];
        for (int y = 0; y < height; y++)
        {
            for (int x = 0; x < width; x++)
            {
                int idx = (y * width + x) * 4;
                if (x < 6)
                {
                    // SDR midtone pixel
                    source[idx] = 0.25f;
                    source[idx + 1] = 0.50f;
                    source[idx + 2] = 0.125f;
                }
                else
                {
                    // HDR specular highlight well above 1.0
                    source[idx] = 4.0f;
                    source[idx + 1] = 2.0f;
                    source[idx + 2] = 1.0f;
                }
                source[idx + 3] = 1.0f;
            }
        }

        byte[] encoded = HexHdrInspector.EncodeRadianceHdrRgbe(width, height, source, useRle);
        Assert.True(HexHdrInspector.TryDecodeRadianceHdr(encoded, out HdrImageBuffer decoded, out string? error), error);
        Assert.Equal(width, decoded.Width);
        Assert.Equal(height, decoded.Height);
        Assert.True(decoded.IsHdrAsset);
        Assert.Equal(HdrGamutClass.Edr, decoded.Gamut);
        Assert.True(decoded.PeakFactor >= 3.9f, $"Expected PeakFactor ~4.0, got {decoded.PeakFactor}");
        Assert.True(decoded.PeakStops >= 1.9f, $"Expected PeakStops ~2.0, got {decoded.PeakStops}");

        // Verify SDR pixel (x=1, y=0)
        int sdrIdx = 1 * 4;
        Assert.InRange(decoded.LinearRgba[sdrIdx], 0.23f, 0.27f);
        Assert.InRange(decoded.LinearRgba[sdrIdx + 1], 0.48f, 0.52f);
        Assert.InRange(decoded.LinearRgba[sdrIdx + 2], 0.11f, 0.14f);

        // Verify HDR pixel (x=8, y=2) recovered > 1.0
        int hdrIdx = (2 * width + 8) * 4;
        Assert.InRange(decoded.LinearRgba[hdrIdx], 3.9f, 4.1f);
        Assert.InRange(decoded.LinearRgba[hdrIdx + 1], 1.9f, 2.1f);
        Assert.InRange(decoded.LinearRgba[hdrIdx + 2], 0.95f, 1.05f);
    }

    [Fact]
    public void OpenExr_scanline_half_and_float_decode_recovers_hdr_values()
    {
        byte[] exrBytes = BuildMinimalUncompressedExr(width: 2, height: 1, r: [0.5f, 5.5f], g: [0.25f, 2.25f], b: [0.125f, 1.5f], halfFloat: true);
        Assert.True(HexHdrInspector.TryDecode(exrBytes, ".exr", out HdrImageBuffer decoded, out string? error), error);
        Assert.Equal(2, decoded.Width);
        Assert.Equal(1, decoded.Height);
        Assert.True(decoded.IsHdrAsset);
        Assert.Equal(HdrGamutClass.Edr, decoded.Gamut);
        Assert.InRange(decoded.LinearRgba[0], 0.49f, 0.51f);
        Assert.InRange(decoded.LinearRgba[4], 5.45f, 5.55f);
        Assert.InRange(decoded.LinearRgba[5], 2.20f, 2.30f);
        Assert.InRange(decoded.LinearRgba[6], 1.45f, 1.55f);
    }

    [Fact]
    public void Exposure_gain_and_step_clamping_behave_as_powers_of_two()
    {
        Assert.Equal(0.25f, HexHdrInspector.ExposureGain(-2.0f), precision: 5);
        Assert.Equal(1.0f, HexHdrInspector.ExposureGain(0.0f), precision: 5);
        Assert.Equal(4.0f, HexHdrInspector.ExposureGain(2.0f), precision: 5);
        Assert.Equal(64.0f, HexHdrInspector.ExposureGain(99.0f), precision: 4);

        var inspector = new HexHdrInspector();
        inspector.StepExposure(1);
        Assert.Equal(0.25f, inspector.ExposureEv, precision: 4);
        inspector.StepExposure(-3);
        Assert.Equal(-0.50f, inspector.ExposureEv, precision: 4);
        inspector.ResetExposure();
        Assert.Equal(0.0f, inspector.ExposureEv, precision: 4);
    }

    [Fact]
    public void False_color_stop_classification_covers_all_exposure_bands()
    {
        Assert.Equal(HdrFalseColorStop.DeepShadow, HexHdrInspector.ClassifyFalseColorStop(0.01f));
        Assert.Equal(HdrFalseColorStop.Shadow, HexHdrInspector.ClassifyFalseColorStop(0.10f));
        Assert.Equal(HdrFalseColorStop.Midtone, HexHdrInspector.ClassifyFalseColorStop(0.18f));
        Assert.Equal(HdrFalseColorStop.Midtone, HexHdrInspector.ClassifyFalseColorStop(0.50f));
        Assert.Equal(HdrFalseColorStop.SdrTop, HexHdrInspector.ClassifyFalseColorStop(0.85f));
        Assert.Equal(HdrFalseColorStop.EdrLow, HexHdrInspector.ClassifyFalseColorStop(1.50f));
        Assert.Equal(HdrFalseColorStop.EdrHigh, HexHdrInspector.ClassifyFalseColorStop(3.00f));
        Assert.Equal(HdrFalseColorStop.Peak, HexHdrInspector.ClassifyFalseColorStop(4.50f));

        // Midtone should be neutral monochrome; peak should be crisp white.
        Vector3 mid = HexHdrInspector.FalseColorRgb(0.40f);
        Assert.Equal(mid.X, mid.Y, precision: 4);
        Assert.Equal(mid.Y, mid.Z, precision: 4);

        Vector3 peak = HexHdrInspector.FalseColorRgb(5.0f);
        Assert.Equal(Vector3.One, peak);
    }

    [Fact]
    public void Out_of_gamut_detection_flags_wide_gamut_and_edr_pixels()
    {
        Assert.False(HexHdrInspector.IsOutOfSrgbGamut(0.5f, 0.5f, 0.5f));
        Assert.Equal(HdrGamutClass.Srgb, HexHdrInspector.ClassifyPixelGamut(0.5f, 0.5f, 0.5f));

        // Specular EDR > 1.0
        Assert.True(HexHdrInspector.IsOutOfSrgbGamut(1.5f, 0.4f, 0.2f));
        Assert.Equal(HdrGamutClass.Edr, HexHdrInspector.ClassifyPixelGamut(1.5f, 0.4f, 0.2f));

        // Saturated Display-P3 green converted to linear sRGB produces negative red primary
        var (sr, sg, sb) = HexHdrInspector.DisplayP3ToLinearSrgb(0.0f, 0.8f, 0.0f);
        Assert.True(sr < 0.0f);
        Assert.True(HexHdrInspector.IsOutOfSrgbGamut(sr, sg, sb));
        Assert.Equal(HdrGamutClass.DisplayP3, HexHdrInspector.ClassifyPixelGamut(sr, sg, sb));
    }

    [Fact]
    public void Pixel_probe_computes_nits_stops_and_formats_telemetry()
    {
        var buffer = HexHdrInspector.FromLinearRgba(2, 1, [0.5f, 0.5f, 0.5f, 1.0f, 2.0f, 2.0f, 2.0f, 1.0f]);
        var inspector = new HexHdrInspector
        {
            ExposureEv = 1.0f,
            SdrWhiteNits = 200.0f
        };

        // Pixel (0, 0) has linear 0.5, +1 EV -> exposed 1.0 -> 200 nits, +0.00 EV, sRGB
        HdrPixelProbe p0 = inspector.ProbePixel(buffer, 0, 0);
        Assert.Equal(1.0f, p0.Luminance, precision: 3);
        Assert.Equal(200.0f, p0.Nits, precision: 1);
        Assert.Equal(0.0f, p0.Stops, precision: 3);
        Assert.Equal(HdrGamutClass.Srgb, p0.Gamut);

        // Pixel (1, 0) has linear 2.0, +1 EV -> exposed 4.0 -> 800 nits, +2.00 EV, EDR
        HdrPixelProbe p1 = inspector.ProbePixel(buffer, 1, 0);
        Assert.Equal(4.0f, p1.Luminance, precision: 3);
        Assert.Equal(800.0f, p1.Nits, precision: 1);
        Assert.Equal(2.0f, p1.Stops, precision: 3);
        Assert.Equal(HdrGamutClass.Edr, p1.Gamut);

        string line = HexHdrInspector.FormatProbeTelemetry(p1);
        Assert.Contains("(1, 0)", line);
        Assert.Contains("800 nits", line);
        Assert.Contains("+2.00 EV", line);
        Assert.Contains("EDR", line);
    }

    [Fact]
    public void Split_wipe_maps_sdr_clipped_left_and_unclipped_hdr_right()
    {
        var (sdrR, _, _) = HexHdrInspector.MapPixelLinear(2.0f, 2.0f, 2.0f, ev: 0.0f, headroom: 2.5f, sdrClamp: true);
        var (hdrR, _, _) = HexHdrInspector.MapPixelLinear(2.0f, 2.0f, 2.0f, ev: 0.0f, headroom: 2.5f, sdrClamp: false);
        Assert.Equal(1.0f, sdrR, precision: 4);
        Assert.Equal(2.0f, hdrR, precision: 4);

        // 4x2 image: row 0 = 1.5 linear, row 1 = 4.0 linear. Split at 0.5 (x < 2 SDR, x >= 2 HDR).
        var buffer = HexHdrInspector.FromLinearRgba(4, 2,
        [
            1.5f, 1.5f, 1.5f, 1.0f,   1.5f, 1.5f, 1.5f, 1.0f,   1.5f, 1.5f, 1.5f, 1.0f,   1.5f, 1.5f, 1.5f, 1.0f,
            4.0f, 4.0f, 4.0f, 1.0f,   4.0f, 4.0f, 4.0f, 1.0f,   4.0f, 4.0f, 4.0f, 1.0f,   4.0f, 4.0f, 4.0f, 1.0f
        ]);

        var inspector = new HexHdrInspector
        {
            SplitCompare = true,
            SplitRatio = 0.5f,
            DisplayHeadroom = 3.0f
        };

        byte[] preview = inspector.RenderPreviewRgba8(buffer);
        // Left SDR side hard-clips both 1.5 and 4.0 identically to 255
        byte sdrRow0 = preview[(0 * 4 + 0) * 4];
        byte sdrRow1 = preview[(1 * 4 + 0) * 4];
        Assert.Equal(255, sdrRow0);
        Assert.Equal(255, sdrRow1);

        // Right HDR side preserves highlight separation between 1.5 and 4.0
        byte hdrRow0 = preview[(0 * 4 + 3) * 4];
        byte hdrRow1 = preview[(1 * 4 + 3) * 4];
        Assert.True(hdrRow0 < hdrRow1, $"Expected HDR side highlight separation: row0={hdrRow0}, row1={hdrRow1}");
    }

    [Fact]
    public void DawnScene_hdr_target_headroom_respects_mode_cap_battery_and_env_override()
    {
        // Auto on HDR display clamps to cap
        Assert.Equal(2.5f, DawnScene.ComputeTargetHdrHeadroom("auto", 2.5f, hdrBatterySdr: true, displayIsHdr: true, displayHeadroom: 3.8f, savesEnergy: false), precision: 4);
        Assert.Equal(1.8f, DawnScene.ComputeTargetHdrHeadroom("auto", 2.5f, hdrBatterySdr: true, displayIsHdr: true, displayHeadroom: 1.8f, savesEnergy: false), precision: 4);

        // Auto on SDR display stays at 1.0x
        Assert.Equal(1.0f, DawnScene.ComputeTargetHdrHeadroom("auto", 2.5f, hdrBatterySdr: true, displayIsHdr: false, displayHeadroom: 1.0f, savesEnergy: false), precision: 4);

        // On forces simulated/inspected headroom up to cap even on SDR displays
        Assert.Equal(2.5f, DawnScene.ComputeTargetHdrHeadroom("on", 2.5f, hdrBatterySdr: true, displayIsHdr: false, displayHeadroom: 1.0f, savesEnergy: false), precision: 4);
        Assert.Equal(3.0f, DawnScene.ComputeTargetHdrHeadroom("on", 3.0f, hdrBatterySdr: true, displayIsHdr: true, displayHeadroom: 4.0f, savesEnergy: false), precision: 4);

        // Off always clamps to strict 1.0x SDR
        Assert.Equal(1.0f, DawnScene.ComputeTargetHdrHeadroom("off", 4.0f, hdrBatterySdr: false, displayIsHdr: true, displayHeadroom: 3.5f, savesEnergy: false), precision: 4);

        // Battery / Low Power Mode compresses EDR back to 1.0x when HdrBatterySdr is enabled
        Assert.Equal(1.0f, DawnScene.ComputeTargetHdrHeadroom("auto", 2.5f, hdrBatterySdr: true, displayIsHdr: true, displayHeadroom: 3.0f, savesEnergy: true), precision: 4);
        Assert.Equal(1.0f, DawnScene.ComputeTargetHdrHeadroom("on", 2.5f, hdrBatterySdr: true, displayIsHdr: true, displayHeadroom: 3.0f, savesEnergy: true), precision: 4);
        // When HdrBatterySdr is false, battery does not clamp EDR
        Assert.Equal(2.5f, DawnScene.ComputeTargetHdrHeadroom("auto", 2.5f, hdrBatterySdr: false, displayIsHdr: true, displayHeadroom: 3.0f, savesEnergy: true), precision: 4);

        // HORIZON_HDR=off kills EDR unconditionally
        Assert.Equal(1.0f, DawnScene.ComputeTargetHdrHeadroom("on", 4.0f, hdrBatterySdr: false, displayIsHdr: true, displayHeadroom: 4.0f, savesEnergy: false, envOverride: "off"), precision: 4);

        // Telemetry formatting
        Assert.Equal("EDR 2.5× · 200 nits · P3", DawnScene.FormatHdrTelemetry(2.5f, 200.0f, displayIsHdr: true, batteryLimited: false));
        Assert.Equal("SDR 1.0× (Battery)", DawnScene.FormatHdrTelemetry(1.0f, 200.0f, displayIsHdr: true, batteryLimited: true));
    }

    [Fact]
    public void Hdr_split_badges_clamp_inside_clipped_image_and_drop_telemetry_suffix_when_compact()
    {
        // Compact 128x80 picture centered inside a much larger viewport: half-width is 64 pt.
        var compactImage = new Horizon.UI.UIRect(new Vector2(200.0f, 120.0f), new Vector2(328.0f, 200.0f));
        float splitX = compactImage.Center.X; // 264.0

        // Full EDR telemetry pill (170 pt) exceeds compact right half (64 - 10 - 6 = 48 pt); falls back to "EDR" (38 pt).
        Assert.True(DawnScene.TryFitHdrSplitBadge(
            compactImage, splitX, rightSide: true, dividerGap: 10.0f, edgeInset: 6.0f,
            fullLabel: "EDR 2.5× · 203 nits · P3", fullWidth: 170.0f,
            compactLabel: "EDR", compactWidth: 38.0f,
            bottom: 166.0f, top: 190.0f,
            out string rightCompactLabel, out Horizon.UI.UIRect rightCompactRect));
        Assert.Equal("EDR", rightCompactLabel);
        Assert.True(rightCompactRect.Min.X >= splitX + 10.0f - 0.01f);
        Assert.True(rightCompactRect.Max.X <= compactImage.Max.X - 6.0f + 0.01f);

        // Full SDR pill (72 pt) also falls back to "SDR" (38 pt) and stays inside clippedImage.Min.X.
        Assert.True(DawnScene.TryFitHdrSplitBadge(
            compactImage, splitX, rightSide: false, dividerGap: 10.0f, edgeInset: 6.0f,
            fullLabel: "SDR 1.0×", fullWidth: 72.0f,
            compactLabel: "SDR", compactWidth: 38.0f,
            bottom: 166.0f, top: 190.0f,
            out string leftCompactLabel, out Horizon.UI.UIRect leftCompactRect));
        Assert.Equal("SDR", leftCompactLabel);
        Assert.True(leftCompactRect.Min.X >= compactImage.Min.X + 6.0f - 0.01f);
        Assert.True(leftCompactRect.Max.X <= splitX - 10.0f + 0.01f);

        // Wide picture keeps full telemetry labels.
        var wideImage = new Horizon.UI.UIRect(new Vector2(40.0f, 40.0f), new Vector2(840.0f, 540.0f));
        Assert.True(DawnScene.TryFitHdrSplitBadge(
            wideImage, wideImage.Center.X, rightSide: true, dividerGap: 10.0f, edgeInset: 6.0f,
            fullLabel: "EDR 2.5× · 203 nits · P3", fullWidth: 170.0f,
            compactLabel: "EDR", compactWidth: 38.0f,
            bottom: 506.0f, top: 530.0f,
            out string wideLabel, out Horizon.UI.UIRect wideRect));
        Assert.Equal("EDR 2.5× · 203 nits · P3", wideLabel);
        Assert.True(wideRect.Max.X <= wideImage.Max.X - 6.0f + 0.01f);

        // Tiny slice where even the compact label wouldn't fit omits the badge instead of overflowing.
        Assert.False(DawnScene.TryFitHdrSplitBadge(
            compactImage, compactImage.Max.X - 12.0f, rightSide: true, dividerGap: 10.0f, edgeInset: 6.0f,
            fullLabel: "EDR 2.5×", fullWidth: 80.0f,
            compactLabel: "EDR", compactWidth: 38.0f,
            bottom: 166.0f, top: 190.0f,
            out _, out _));
    }

    private static byte[] BuildMinimalUncompressedExr(int width, int height, float[] r, float[] g, float[] b, bool halfFloat)
    {
        using var ms = new MemoryStream();
        using var bw = new BinaryWriter(ms, Encoding.ASCII, leaveOpen: true);

        // Magic + version 2 (scanline)
        bw.Write([0x76, 0x2F, 0x31, 0x01]);
        bw.Write(2);

        // channels attribute (alphabetical: B, G, R)
        using (var chMs = new MemoryStream())
        using (var chBw = new BinaryWriter(chMs, Encoding.ASCII, leaveOpen: true))
        {
            int pixelType = halfFloat ? 1 : 2;
            foreach (string name in new[] { "B", "G", "R" })
            {
                chBw.Write(Encoding.ASCII.GetBytes(name));
                chBw.Write((byte)0);
                chBw.Write(pixelType);
                chBw.Write((byte)0); // pLinear
                chBw.Write([0, 0, 0]);
                chBw.Write(1); // xSampling
                chBw.Write(1); // ySampling
            }
            chBw.Write((byte)0); // end of chlist
            WriteExrAttr(bw, "channels", "chlist", chMs.ToArray());
        }

        WriteExrAttr(bw, "compression", "compression", [0]); // NONE

        var box = new byte[16];
        BinaryPrimitives.WriteInt32LittleEndian(box.AsSpan(0, 4), 0);
        BinaryPrimitives.WriteInt32LittleEndian(box.AsSpan(4, 4), 0);
        BinaryPrimitives.WriteInt32LittleEndian(box.AsSpan(8, 4), width - 1);
        BinaryPrimitives.WriteInt32LittleEndian(box.AsSpan(12, 4), height - 1);
        WriteExrAttr(bw, "dataWindow", "box2i", box);
        WriteExrAttr(bw, "lineOrder", "lineOrder", [0]);

        bw.Write((byte)0); // end of header

        long offsetTablePos = ms.Position;
        for (int y = 0; y < height; y++)
            bw.Write(0UL);

        int bytesPerSample = halfFloat ? 2 : 4;
        var offsets = new ulong[height];
        for (int y = 0; y < height; y++)
        {
            offsets[y] = (ulong)ms.Position;
            bw.Write(y);
            bw.Write(width * 3 * bytesPerSample);
            foreach (float[] ch in new[] { b, g, r })
            {
                for (int x = 0; x < width; x++)
                {
                    float val = ch[y * width + x];
                    if (halfFloat)
                        bw.Write(BitConverter.HalfToUInt16Bits((Half)val));
                    else
                        bw.Write(val);
                }
            }
        }

        ms.Position = offsetTablePos;
        for (int y = 0; y < height; y++)
            bw.Write(offsets[y]);

        return ms.ToArray();
    }

    private static void WriteExrAttr(BinaryWriter bw, string name, string type, byte[] payload)
    {
        bw.Write(Encoding.ASCII.GetBytes(name));
        bw.Write((byte)0);
        bw.Write(Encoding.ASCII.GetBytes(type));
        bw.Write((byte)0);
        bw.Write(payload.Length);
        bw.Write(payload);
    }
    [Theory]
    [InlineData("auto", 2.5f, "EDR 2.50×")]
    [InlineData("on", 2.5f, "EDR 2.50×")]
    [InlineData("off", 1.0f, "SDR 1.00×")]
    public void Mac_edr_labels_report_the_policy_headroom_without_a_spring_sample(string mode, float used, string label)
    {
        var status = new DawnScene.MacEdrTelemetry(mode, 5.0f, 3.54f, used, mode != "off", false);
        Assert.Equal(label, status.Headroom);
        Assert.StartsWith(mode + ": potential=5.00x, current=3.54x", status.Details);
        Assert.Contains(FormattableString.Invariant($"tone mapping={used:F2}x"), status.Details);
    }
}
