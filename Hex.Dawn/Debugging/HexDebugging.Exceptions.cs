using Horizon.UI.Components;
using Horizon.UI.Scripting;

namespace Hex.Dawn;

internal sealed partial class HexDebugging
{
    private bool exceptionUpdatePending;
    internal IReadOnlyList<DebugExceptionFilter> ExceptionFilters => debugging?.ExceptionFilters ?? [];
    internal bool BreaksOnException(string id) => debugging?.BreaksOnException(id) == true;

    internal static IReadOnlyList<DebugExceptionFilter> DefaultCoreClrExceptionFilters(Func<string, string> said) =>
    [
        new("all", said("debugging.exception_filter_all"), said("debugging.exception_filter_all_help"), false),
        new("user-unhandled", said("debugging.exception_filter_user_unhandled"), said("debugging.exception_filter_user_unhandled_help"), true)
    ];

    internal IReadOnlyList<(DebugExceptionFilter Filter, bool Enabled)> ExceptionFilterStates()
    {
        if (debugging is { State: not DebugState.Ended, ExceptionFilters.Count: > 0 } session)
            return [.. session.ExceptionFilters.Select(filter => (filter, session.BreaksOnException(filter.Id)))];

        return
        [
            .. DefaultCoreClrExceptionFilters(key => context.Strings.Said(key))
                .Select(filter => (filter, context.Settings.Values.ExceptionBreakpoints.GetValueOrDefault(DebugSession.CORECLR + "/" + filter.Id, filter.Default)))
        ];
    }

    internal void ToggleExceptionFilter(string id, bool enabled)
    {
        if (debugging is { State: not DebugState.Ended, ExceptionFilters.Count: > 0 } session)
        {
            SetExceptionFilter(id, enabled);
            return;
        }
        if (building) return;
        context.Settings.Values.ExceptionBreakpoints[DebugSession.CORECLR + "/" + id] = enabled;
        context.Settings.Save();
        context.Panels.RefreshSide(HexSide.Debug);
    }

    private UITreeItem ExceptionBreakpointsSection()
    {
        var section = new UITreeItem(context.Strings.Said("debugging.exception_breakpoints"), "warning")
        {
            Expandable = true,
            Expanded = true,
            Children = []
        };
        foreach (var (filter, enabled) in ExceptionFilterStates())
        {
            string filterId = filter.Id;
            bool next = !enabled;
            section.Children.Add(new UITreeItem(filter.Label, enabled ? "circle-filled" : "circle")
            {
                IconColor = enabled ? context.Panels.Error : context.Panels.Dim,
                Color = enabled ? null : context.Panels.Dim,
                Detail = enabled ? filter.Description : context.Strings.Said("debugging.off"),
                Tooltip = filter.Description.Length > 0 ? $"{filter.Label}\n{filter.Description}" : filter.Label,
                Tag = new SideTag(Pressed: () => ToggleExceptionFilter(filterId, next))
            });
        }
        return section;
    }

    private void ExceptionSettings()
    {
        if (exceptionUpdatePending || debugging is not { } session) return;
        var menu = new Menu("exception-filters");
        foreach (var filter in session.ExceptionFilters)
        {
            bool enabled = session.BreaksOnException(filter.Id);
            menu.Add(filter.Label, () => SetExceptionFilter(filter.Id, !enabled), icon: enabled ? "circle-filled" : "circle");
        }
        context.Windows.Menu(menu);
    }

    internal void SetExceptionFilter(string id, bool enabled)
    {
        if (exceptionUpdatePending || debugging is not { } session) return;
        exceptionUpdatePending = true;
        string kind = debuggingKind;
        string[] filters = session.ExceptionFilters.Where(filter => filter.Id == id ? enabled : session.BreaksOnException(filter.Id)).Select(filter => filter.Id).ToArray();
        _ = Change();
        async Task Change()
        {
            try
            {
                await session.SetExceptionBreakpoints(filters).ConfigureAwait(false);
                debugWork.Enqueue(() =>
                {
                    if (!ReferenceEquals(debugging, session)) return;
                    context.Settings.Values.ExceptionBreakpoints[kind + "/" + id] = enabled;
                    context.Settings.Save();
                    context.Panels.RefreshSide(HexSide.Debug);
                });
            }
            catch (Exception error)
            {
                debugWork.Enqueue(() => context.Notices.Say(context.Strings.Said("debugging.exception_settings_failed", ("why", error.Message)), error: true));
            }
            finally { debugWork.Enqueue(() => exceptionUpdatePending = false); }
        }
    }
}
