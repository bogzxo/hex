namespace Hex.Core.Photos;

// An animated GIF or WebP's frames through WIC, composed onto the canvas the way a browser plays them (PhotoCanvas),
// each made smaller to fit, and given up on (null, the first frame stays) once they'd weigh more than a cap.
internal static unsafe partial class PhotoWic
{
    private const int DECODER_QUERY_READER = 8;
    private const ushort VT_UI1 = 17;

    /// <summary>
    /// Every frame of an animated picture at the size it fits, with its delay. Null when it isn't animated, can't be read
    /// as one, or its frames would weigh more than <paramref name="byteCap"/> (the first frame is what's shown then).
    /// </summary>
    public static PhotoAnimation? Frames(string path, PhotoFit fit, long byteCap, CancellationToken token = default)
    {
        using var chain = new Chain();
        nint wic = Factory();
        nint decoder;
        fixed (char* name = path)
            if (((delegate* unmanaged[Stdcall]<nint, char*, Guid*, uint, int, nint*, int>)Slot(wic, FACTORY_DECODER_FROM_FILENAME))(
                    wic, name, null, GENERIC_READ, DECODE_METADATA_ON_DEMAND, &decoder) < 0)
                return null;
        chain.Add(decoder);

        uint count;
        if (((delegate* unmanaged[Stdcall]<nint, uint*, int>)Slot(decoder, DECODER_FRAME_COUNT))(decoder, &count) < 0 || count < 2)
            return null;

        // The canvas: a GIF's logical screen, or the first frame's size for a kind that has none
        int canvasWidth = 0, canvasHeight = 0;
        nint decoderReader;
        if (((delegate* unmanaged[Stdcall]<nint, nint*, int>)Slot(decoder, DECODER_QUERY_READER))(decoder, &decoderReader) >= 0 && decoderReader != 0)
        {
            chain.Add(decoderReader);
            canvasWidth = Read(decoderReader, "/logscrdesc/Width") as int? ?? 0;
            canvasHeight = Read(decoderReader, "/logscrdesc/Height") as int? ?? 0;
        }

        var (fitWidth, fitHeight) = (0, 0);
        PhotoCanvas? canvas = null;
        List<PhotoPixels> frames = [];
        List<int> delays = [];
        long bytes = 0;
        for (uint i = 0; i < count; i++)
        {
            token.ThrowIfCancellationRequested();
            using var frameChain = new Chain();
            nint frame;
            if (((delegate* unmanaged[Stdcall]<nint, uint, nint*, int>)Slot(decoder, DECODER_FRAME))(decoder, i, &frame) < 0)
                return null;
            frameChain.Add(frame);

            uint width, height;
            if (((delegate* unmanaged[Stdcall]<nint, uint*, uint*, int>)Slot(frame, SOURCE_SIZE))(frame, &width, &height) < 0)
                return null;

            int left = 0, top = 0, disposal = 1, delay = PhotoAnimation.USUAL_DELAY;
            nint reader;
            if (((delegate* unmanaged[Stdcall]<nint, nint*, int>)Slot(frame, FRAME_QUERY_READER))(frame, &reader) >= 0 && reader != 0)
            {
                frameChain.Add(reader);
                left = Read(reader, "/imgdesc/Left") as int? ?? 0;
                top = Read(reader, "/imgdesc/Top") as int? ?? 0;
                disposal = Read(reader, "/grctlext/Disposal") as int? ?? 1;
                if (Read(reader, "/grctlext/Delay") is int hundredths)
                    delay = PhotoAnimation.DelayOf(hundredths);
                // A WebP's frame says its duration in milliseconds, in its ANMF chunk
                else if (Read(reader, "/ANMF/FrameDuration") is int milliseconds)
                    delay = milliseconds < PhotoAnimation.LEAST_DELAY ? PhotoAnimation.USUAL_DELAY : milliseconds;
            }

            if (canvas is null)
            {
                if (canvasWidth <= 0 || canvasHeight <= 0)
                    (canvasWidth, canvasHeight) = ((int)width, (int)height);
                canvas = new PhotoCanvas(canvasWidth, canvasHeight);
                (fitWidth, fitHeight) = fit.For(canvasWidth, canvasHeight);
            }

            PhotoPixels pixels;
            try
            {
                pixels = Copy(Convert(frame, Rgba, frameChain), width, height);
            }
            catch (IOException)
            {
                return null;
            }

            byte[] seen = canvas.Draw(pixels, left, top, disposal);
            PhotoPixels shown = PhotoScale.Down(new PhotoPixels(canvasWidth, canvasHeight, seen), fitWidth, fitHeight);
            bytes += shown.Bytes;
            if (bytes > byteCap)
                return null;
            frames.Add(shown);
            delays.Add(delay);
        }

        return new PhotoAnimation(fitWidth, fitHeight, frames, delays);
    }
}
