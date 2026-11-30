using Horizon.Platform;

namespace Hex.Core;

/// <summary>Combines the editor and terminal work into a single process-wide OS assertion.</summary>
internal sealed class WorkActivity(TimeProvider clock, Func<string, IDisposable> hold)
{
    private static readonly TimeSpan Interval = TimeSpan.FromSeconds(1);
    internal static WorkActivity Shared { get; } = new(TimeProvider.System, PlatformActivity.Hold);

    private readonly TimeProvider time = clock;
    private readonly Lock gate = new();
    private IDisposable? lease;
    private int activeSources;
    private long? idleSince;

    internal Source Track() => new(this);

    private void SetActive(Source source, bool active, bool remove)
    {
        lock (gate)
        {
            if (source.Removed)
                return;

            source.Removed = remove;
            if (source.Active != active)
            {
                activeSources += active ? 1 : -1;
                source.Active = active;
            }

            if (activeSources > 0)
            {
                idleSince = null;
                lease ??= hold("Hex is running agents, tasks or terminal jobs");
            }
            else if (lease is not null)
            {
                long now = time.GetTimestamp();
                idleSince ??= now;
                if (remove || time.GetElapsedTime(idleSince.Value, now) >= Interval)
                {
                    lease.Dispose();
                    lease = null;
                    idleSince = null;
                }
            }
        }
    }

    internal sealed class Source(WorkActivity owner) : IDisposable
    {
        private long? sampledAt;
        internal bool Active { get; set; }
        internal bool Removed { get; set; }

        internal bool SamplingDue()
        {
            long now = owner.time.GetTimestamp();
            if (sampledAt is { } previous && owner.time.GetElapsedTime(previous, now) < Interval)
                return false;

            sampledAt = now;
            return true;
        }

        internal void Update(bool agent = false, bool task = false, bool foregroundJob = false) =>
            owner.SetActive(this, agent || task || foregroundJob, remove: false);

        public void Dispose() => owner.SetActive(this, active: false, remove: true);
    }
}
