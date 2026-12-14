using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Windows.Automation;
using System.Windows.Automation.Text;

internal static partial class Program
{
    delegate nint KeyboardProc(int code, nint message, nint data);
    static readonly KeyboardProc callback = Keyboard;
    static volatile nint hook, target;
    static volatile Keys trigger = Keys.F8;
    static bool pressed;
    static volatile bool escape;
    [DllImport("user32")] static extern nint SetWindowsHookExW(int kind, KeyboardProc proc, nint module, uint thread);
    [DllImport("kernel32")] static extern nint GetModuleHandleW(nint name);
    [DllImport("user32")] static extern nint CallNextHookEx(nint hook, int code, nint message, nint data);
    [DllImport("user32")] static extern nint GetForegroundWindow();
    [DllImport("user32")] static extern uint GetWindowThreadProcessId(nint hwnd, out int pid);
    [DllImport("user32")] static extern uint SendInput(uint count, Input[] inputs, int size);
    [DllImport("user32", CharSet = CharSet.Unicode)] static extern short VkKeyScanW(char ch);

    // The companion is published for x64. INPUT's union starts at offset 8.
    [StructLayout(LayoutKind.Explicit, Size = 40)]
    struct Input
    {
        [FieldOffset(0)] public uint Type;
        [FieldOffset(8)] public ushort Key;
        [FieldOffset(10)] public ushort Unicode;
        [FieldOffset(12)] public uint Flags;
    }

    // Windows removes a low-level hook when the owning thread stalls. Keep
    // SAPI initialization, UI Automation and pipe writes off its message pump.
    static void InstallHook()
    {
        var thread = new Thread(() =>
        {
            hook = SetWindowsHookExW(13, callback, GetModuleHandleW(0), 0);
            if (hook != 0) Application.Run();
        }) { IsBackground = true, Name = "Earshot shortcut" };
        thread.Start();
    }

    static nint Keyboard(int code, nint message, nint data)
    {
        if (code >= 0 && (Marshal.ReadInt32(data, 8) & 0x10) == 0)
        {
            Keys key = (Keys)Marshal.ReadInt32(data);
            bool down = message is 0x100 or 0x104;
            void Emit(string kind)
            {
                var at = DateTimeOffset.UtcNow.ToUnixTimeMilliseconds();
                dispatcher.BeginInvoke(() => Send("key", kind, at));
            }
            if (key == trigger)
            {
                if (pressed != down)
                {
                    pressed = down;
                    if (down) target = GetForegroundWindow();
                    Emit(down ? "press" : "release");
                }
                return 1;
            }
            if (down && key == Keys.Escape && (pressed || escape)) { Emit("escape"); return 1; }
            if (down && pressed) Emit(key is Keys.LControlKey or Keys.RControlKey ? "command" : "chord");
        }
        return CallNextHookEx(hook, code, message, data);
    }

    static bool SendInputs(Input[] inputs) => SendInput((uint)inputs.Length, inputs, Marshal.SizeOf<Input>()) == inputs.Length;

    static Input[] Characters(string text) => text.SelectMany(ch => new[] {
        new Input { Type = 1, Unicode = ch, Flags = 4 },
        new Input { Type = 1, Unicode = ch, Flags = 6 }
    }).ToArray();

    static bool Insert(string text)
    {
        // No clipboard race, no transient dictation in clipboard history.
        if (target != 0 && target == GetForegroundWindow() && SendInputs(Characters(text))) return true;
        Clipboard.SetText(text);
        return false;
    }

    static bool Shortcut(string key, int[] modifiers)
    {
        var keys = modifiers.ToList();
        if (key.Length == 1)
        {
            var code = VkKeyScanW(key[0]);
            if (code == -1) return false;
            if ((code & 256) != 0 && !keys.Contains(16)) keys.Add(16);
            keys.Add(code & 255);
        }
        else if (Enum.TryParse<Keys>(key, true, out var named)) keys.Add((int)named);
        else return false;
        return SendInputs(keys.Select(k => new Input { Type = 1, Key = (ushort)k })
            .Concat(keys.AsEnumerable().Reverse().Select(k => new Input { Type = 1, Key = (ushort)k, Flags = 2 })).ToArray());
    }

    static IEnumerable<(string[] path, AutomationElement item)> Menu(AutomationElement root, string[] prefix)
    {
        if (prefix.Length > 6) yield break;
        var items = root.FindAll(TreeScope.Children, new PropertyCondition(AutomationElement.ControlTypeProperty, ControlType.MenuItem));
        foreach (AutomationElement child in items)
        {
            string[] path = [..prefix, child.Current.Name.Replace("&", "")];
            yield return (path, child);
            foreach (var nested in Menu(child, path)) yield return nested;
        }
    }

    static IEnumerable<(string[] path, AutomationElement item)> Menu(nint window)
    {
        var bar = AutomationElement.FromHandle(window).FindFirst(TreeScope.Descendants,
            new PropertyCondition(AutomationElement.ControlTypeProperty, ControlType.MenuBar));
        return bar == null ? [] : Menu(bar, []);
    }

    static bool InvokeMenu(int pid, string[] path)
    {
        var window = GetForegroundWindow();
        GetWindowThreadProcessId(window, out int current);
        if (current != pid) return false;
        foreach (var entry in Menu(window))
            if (entry.path.SequenceEqual(path) && entry.item.TryGetCurrentPattern(InvokePattern.Pattern, out var action))
            {
                ((InvokePattern)action).Invoke();
                return true;
            }
        return false;
    }

    static string? Address(AutomationElement root)
    {
        var address = root.FindFirst(TreeScope.Descendants,
            new OrCondition(new PropertyCondition(AutomationElement.AutomationIdProperty, "urlbar-input"),
                new PropertyCondition(AutomationElement.NameProperty, "Address and search bar")));
        if (address != null && address.TryGetCurrentPattern(ValuePattern.Pattern, out var field) && field is ValuePattern value)
        {
            var raw = value.Current.Value;
            if (!raw.Contains("://")) raw = "https://" + raw;
            if (Uri.TryCreate(raw, UriKind.Absolute, out var uri) && uri.Scheme is "http" or "https") return uri.AbsoluteUri;
        }
        return null;
    }

    static object Focus(bool commands)
    {
        var window = GetForegroundWindow();
        GetWindowThreadProcessId(window, out int pid);
        using var process = Process.GetProcessById(pid);
        var name = process.ProcessName;
        var before = "";
        var menu = new List<string[]>();
        string? url = null;
        try
        {
            if (commands)
            {
                menu.AddRange(Menu(window).Where(m => m.item.Current.IsEnabled).Select(m => m.path));
                if (name.ToLowerInvariant() is "chrome" or "msedge" or "firefox" or "brave")
                {
                    url = Address(AutomationElement.FromHandle(window));
                }
            }
            else if (AutomationElement.FocusedElement is { } focus && !focus.Current.IsPassword &&
                focus.TryGetCurrentPattern(TextPattern.Pattern, out var pattern) &&
                ((TextPattern)pattern).GetSelection().FirstOrDefault() is { } range)
            {
                range.MoveEndpointByRange(TextPatternRangeEndpoint.End, range, TextPatternRangeEndpoint.Start);
                range.MoveEndpointByUnit(TextPatternRangeEndpoint.Start, TextUnit.Character, -1500);
                before = range.GetText(1500);
            }
        }
        catch (Exception e) when (e is ElementNotAvailableException or InvalidOperationException or COMException) { }
        return new { pid, name, before, menu, url };
    }
}
