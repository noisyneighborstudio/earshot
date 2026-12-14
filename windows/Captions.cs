using System.Diagnostics;
using System.Windows.Automation;

internal static partial class Program
{
    static int readingCaptions;
    static string? enabledFor;

    // UI Automation calls into another app may stall. Don't block the HUD or
    // speech callbacks, and never pile up workers for a slow provider.
    static void ReadCaptions(long request, string session, string title, bool enable)
    {
        if (Interlocked.Exchange(ref readingCaptions, 1) != 0)
        {
            Send("reply", request, Array.Empty<string[]>());
            return;
        }
        Task.Run(() =>
        {
            try { Send("reply", request, MeetCaptions(session, title, enable)); }
            catch (Exception e) { Send("reply", request, null, e.Message); }
            finally { Interlocked.Exchange(ref readingCaptions, 0); }
        });
    }

    static List<string[]> MeetCaptions(string session, string title, bool enable)
    {
        var window = GetForegroundWindow();
        GetWindowThreadProcessId(window, out int pid);
        using var process = Process.GetProcessById(pid);
        if (title.Length == 0 || process.MainWindowTitle != title || process.ProcessName.ToLowerInvariant()
            is not ("chrome" or "msedge" or "firefox" or "brave")) return [];
        var root = AutomationElement.FromHandle(window);
        // Require the browser's own address field, outside the web document.
        var toolbar = root.FindFirst(TreeScope.Descendants,
            new PropertyCondition(AutomationElement.ControlTypeProperty, ControlType.ToolBar));
        if (toolbar == null || !Uri.TryCreate(Address(toolbar), UriKind.Absolute, out var url)
            || url.Scheme != "https" || url.Host != "meet.google.com") return [];
        var page = root.FindFirst(TreeScope.Descendants,
            new PropertyCondition(AutomationElement.ControlTypeProperty, ControlType.Document));
        if (page == null) return [];
        var region = page.FindFirst(TreeScope.Descendants,
            new OrCondition(new PropertyCondition(AutomationElement.NameProperty, "Captions"),
                new PropertyCondition(AutomationElement.NameProperty, "Live captions")));
        if (region == null && enable && enabledFor != session)
        {
            var buttons = page.FindAll(TreeScope.Descendants,
                new PropertyCondition(AutomationElement.ControlTypeProperty, ControlType.Button));
            foreach (AutomationElement button in buttons)
            {
                if (!button.Current.Name.StartsWith("Turn on captions", StringComparison.OrdinalIgnoreCase)
                    || !button.TryGetCurrentPattern(InvokePattern.Pattern, out var action)) continue;
                if (window != GetForegroundWindow() || process.MainWindowTitle != title) return [];
                enabledFor = session;
                ((InvokePattern)action).Invoke();
                break;
            }
        }
        if (region == null) return [];
        var text = new PropertyCondition(AutomationElement.ControlTypeProperty, ControlType.Text);
        var rows = new List<string[]>();
        foreach (AutomationElement group in region.FindAll(TreeScope.Children, Condition.TrueCondition))
        {
            var words = group.FindAll(TreeScope.Descendants, text).Cast<AutomationElement>()
                .Select(e => e.Current.Name.Trim()).Where(s => s.Length != 0).ToArray();
            if (words.Length >= 2) rows.Add([words[0], string.Join(" ", words.Skip(1))]);
        }
        return rows.TakeLast(2).ToList();
    }
}
