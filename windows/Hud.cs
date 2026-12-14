using System.Runtime.InteropServices;
using System.Text.Json;
using System.Windows.Interop;
using System.Windows.Media.Animation;
using W = System.Windows;
using C = System.Windows.Controls;
using M = System.Windows.Media;
using Shapes = System.Windows.Shapes;
using static System.Windows.Visibility;

internal partial class Hud : W.Window
{
    static readonly double[] Wave = [.2, .65, 1, .55, .25];
    readonly System.Windows.Threading.DispatcherTimer splash = new() { Interval = TimeSpan.FromMilliseconds(2400) };
    readonly List<(string Label, string Op, string Arg)> buttons = [];
    string indicator = "", dock = "";
    bool dragging, moved, interactive;
    W.Point? origin;

    [DllImport("user32")] static extern int GetWindowLongW(nint hwnd, int index);
    [DllImport("user32")] static extern int SetWindowLongW(nint hwnd, int index, int value);
    [DllImport("user32")] static extern bool SetWindowPos(nint hwnd, nint after, int x, int y, int w, int h, uint flags);

    public Hud()
    {
        InitializeComponent();
        SourceInitialized += (_, _) =>
        {
            var handle = new WindowInteropHelper(this).Handle;
            // WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW. Dictation must retain the editor's focus.
            SetWindowLongW(handle, -20, GetWindowLongW(handle, -20) | 0x08000080);
        };
        splash.Tick += (_, _) => { splash.Stop(); Program.Send("action", "splash_done", ""); };
        for (int i = 0; i < 5; i++)
            Bars.Children.Add(new Shapes.Rectangle
            {
                Width = 3,
                Height = 4,
                RadiusX = 1.5,
                RadiusY = 1.5,
                VerticalAlignment = W.VerticalAlignment.Center,
                Margin = new W.Thickness(0, 0, i == 4 ? 0 : 3, 0)
            });
        Surface.MouseEnter += (_, _) => { if (interactive) Program.Send("action", "overlay_hover", "true"); };
        Surface.MouseLeave += (_, _) => { if (interactive) Program.Send("action", "overlay_hover", "false"); };
        Surface.MouseLeftButtonDown += (_, e) =>
        {
            if (dock == "overlay") return;
            origin = e.GetPosition(this);
            Surface.CaptureMouse();
        };
        Surface.MouseMove += (_, e) =>
        {
            if (origin is not { } start || !Surface.IsMouseCaptured) return;
            var delta = e.GetPosition(this) - start;
            if (!dragging && delta.Length < 5) return;
            dragging = moved = true;
            Left += delta.X;
            Top += delta.Y;
        };
        Surface.MouseLeftButtonUp += (_, _) =>
        {
            if (!Surface.IsMouseCaptured) return;
            if (dragging)
            {
                var pt = System.Windows.Forms.Cursor.Position;
                var area = Screen.FromPoint(pt).WorkingArea;
                double x = (pt.X - area.Left) / (double)area.Width;
                double y = (pt.Y - area.Top) / (double)area.Height;
                var edges = new[] { (x, "left"), (1 - x, "right"), (y, "top"), (1 - y, "bottom") };
                Program.Send("action", "set_pill_dock", edges.MinBy(pair => pair.Item1).Item2);
            }
            Surface.ReleaseMouseCapture();
        };
        Surface.LostMouseCapture += (_, _) => { dragging = false; origin = null; };
    }

    M.Brush Ink(string name) => (M.Brush)FindResource(name);
    static string TextOf(JsonElement s, string name) =>
        s.TryGetProperty(name, out var value) ? value.GetString() ?? "" : "";
    static bool Flag(JsonElement s, string name) =>
        s.TryGetProperty(name, out var value) && value.GetBoolean();

    void Meter(JsonElement state, string kind, string color = "Live")
    {
        if (kind != indicator)
        {
            Bars.LayoutTransform = kind == "wave" ? new M.ScaleTransform(.76, .9) : null;
            indicator = kind;
            Bars.Visibility = kind is "meter" or "wave" ? Visible : Collapsed;
            Dot.Visibility = kind == "dot" ? Visible : Collapsed;
            Spinner.Visibility = kind == "spinner" ? Visible : Collapsed;
            Indicator.Width = kind == "meter" ? 27 : kind == "wave" ? 22 : 16;
            Symbol.Text = kind switch
            {
                "phone" => "\uE717",
                "error" => "\uE783",
                "question" => "\uE897",
                "clipboard" => "\uE77F",
                "done" => "\uE73E",
                _ => ""
            };
            Rotation.BeginAnimation(M.RotateTransform.AngleProperty, kind == "spinner"
                ? new DoubleAnimation(0, 360, TimeSpan.FromSeconds(.85)) { RepeatBehavior = RepeatBehavior.Forever } : null);
            Dot.BeginAnimation(OpacityProperty, kind == "dot"
                ? new DoubleAnimation(.55, 1, TimeSpan.FromSeconds(.65)) { AutoReverse = true, RepeatBehavior = RepeatBehavior.Forever } : null);
        }
        Symbol.Foreground = kind == "phone" ? M.Brushes.MediumSeaGreen : Ink(color);
        if (Bars.Visibility != Visible) return;
        for (int i = 0; i < 5; i++)
        {
            var bar = (Shapes.Rectangle)Bars.Children[i];
            bar.Fill = Ink(color);
            double v = kind == "wave" ? Wave[i] :
                state.TryGetProperty("bars", out var levels) ? levels[i].GetDouble() : 0;
            double height = 4 + 16 * Math.Clamp(v, 0, 1);
            if (bar.Tag is double last && last == height) continue;
            bar.Tag = height;
            bar.BeginAnimation(HeightProperty, IsVisible
                ? new DoubleAnimation(bar.Height, height, TimeSpan.FromMilliseconds(80)) : null);
            bar.Height = height;
        }
    }

    void Actions(List<(string Label, string Op, string Arg)> items, bool lower = false)
    {
        C.Panel panel = lower ? LowerActions : InlineActions;
        if (items.SequenceEqual(buttons) && panel.Children.Count == items.Count) return;
        InlineActions.Children.Clear();
        LowerActions.Children.Clear();
        buttons.Clear();
        buttons.AddRange(items);
        foreach (var (label, op, arg) in buttons)
        {
            var button = new C.Button { Content = label, MaxWidth = 230, ToolTip = label };
            if (op is "record_start" or "record_stop")
            {
                button.Background = Ink("Recording");
                button.MinWidth = op == "record_stop" ? 70 : 82;
                var stack = new C.StackPanel { Orientation = C.Orientation.Horizontal };
                W.FrameworkElement icon = op == "record_stop"
                    ? new Shapes.Rectangle { Width = 9, Height = 9, RadiusX = 1.5, RadiusY = 1.5, Fill = M.Brushes.White }
                    : new Shapes.Ellipse { Width = 11, Height = 11, Stroke = M.Brushes.White, StrokeThickness = 2 };
                icon.Margin = new W.Thickness(0, 0, 6, 0);
                stack.Children.Add(icon);
                stack.Children.Add(new C.TextBlock { Text = label });
                button.Content = stack;
            }
            button.Click += (_, _) => Program.Send("action", op, arg);
            panel.Children.Add(button);
        }
    }

    public void UpdatePill(JsonElement s)
    {
        if (!Flag(s, "visible")) { Hide(); return; }
        string Get(string name) => TextOf(s, name);
        string side = Get("dock");
        bool vertical = side is "left" or "right";
        bool call = Get("mode") == "callPrompt", writing = Get("mode") == "summarizing";
        if (ContextMenu == null)
        {
            ContextMenu = new C.ContextMenu();
            foreach (var edge in new[] { "Top", "Bottom", "Left", "Right" })
            {
                var item = new C.MenuItem { Header = edge };
                item.Click += (_, _) => Program.Send("action", "set_pill_dock", edge.ToLowerInvariant());
                ContextMenu.Items.Add(item);
            }
        }
        Grip.Visibility = vertical ? Collapsed : Visible;
        Badge.Visibility = Collapsed;
        Meter(s, call ? "phone" : writing ? "spinner" : Flag(s, "is_note") ? "meter" : "dot", "Recording");
        Heading.Text = call ? (Get("call_platform") + " call detected").Trim() :
            Get("title") == "" ? "Recording" : Get("title");
        Detail.Text = call ? (vertical ? "Record and summarize it?" : "Let others know you’re transcribing.") :
            writing ? "Writing notes…" : string.Join(" · ", new[] { Get("elapsed"), Get("detail") }.Where(x => x != ""));
        List<(string, string, string)> items = [];
        if (call)
        {
            items.Add(("Not Now", "dismiss_call_prompt", ""));
            items.Add(("Record", "record_start", "call"));
        }
        else if (!writing) items.Add(("Stop", "record_stop", ""));
        Actions(items, vertical);
        Info.Margin = vertical ? new W.Thickness(14, 0, 14, 0) : new W.Thickness(13, 0, 10, 0);
        LowerActions.Margin = new W.Thickness(0, 0, 0, vertical && !writing ? 13 : 0);
        Plate.CornerRadius = new W.CornerRadius(vertical ? 20 : 24);
        Present(side, vertical ? 240 : 460, vertical ? 108 : 48);
    }

    public void UpdateOverlay(JsonElement s)
    {
        if (!Flag(s, "visible")) { splash.Stop(); Hide(); return; }
        string Get(string name) => TextOf(s, name);
        bool Has(string name) => Flag(s, name);
        bool greeting = Has("is_greeting") && Get("phase") == "idle" && Get("notice_kind") == "";
        bool handsFree = Get("phase") == "handsFree", command = Has("is_command");
        bool processing = Get("phase") == "processing";
        var notice = Get("notice_kind");
        if (greeting) splash.Start(); else splash.Stop();
        Grip.Visibility = Detail.Visibility = Collapsed;
        Badge.Visibility = command && !processing && notice == "" ? Visible : Collapsed;
        Plate.CornerRadius = new W.CornerRadius(22);
        Plate.Background = Ink("Overlay");
        Plate.BorderBrush = Ink(greeting ? "Greeting" : "Rim");
        Plate.BorderThickness = new W.Thickness(greeting ? 1.5 : 1);
        var status = handsFree ? "Hands-free" : "Listening…";
        var partial = Get("partial");
        var label = greeting ? "Earshot is on" : notice != "" ? Get("notice_text") :
            processing ? Has("asking_claude") ? "Asking Claude…" : command ? "Working…" : "Writing…" :
            partial.Length > 0 ? partial : status;
        Meter(s, greeting ? "wave" : notice != "" ? notice : processing ? "spinner" : "meter",
            notice == "error" ? "Recording" : command ? "Command" : "Live");
        Heading.FontSize = 14;
        Heading.FontWeight = greeting ? W.FontWeights.SemiBold : W.FontWeights.Normal;
        Heading.Text = label;
        List<(string, string, string)> items = [];
        if (Get("offer_phrase") != "") items.Add(("Remember “" + Get("offer_phrase") + "”", "overlay_remember", ""));
        if (Has("has_edit")) items.Add(("Edit", "overlay_edit", ""));
        if (Has("has_learned_undo")) items.Add(("Undo", "overlay_undo_learned", ""));
        if (s.TryGetProperty("options", out var options) && options.GetArrayLength() > 0)
        {
            int i = 0;
            foreach (var option in options.EnumerateArray()) items.Add((option.GetString()!, "overlay_choose", (i++).ToString()));
            items.Add(("Dismiss", "overlay_dismiss_question", ""));
        }
        if (handsFree) items.Add(("Press " + Get("hotkey_short") + " to finish", "hotkey_event", "finish"));
        interactive = items.Count > 0;
        Actions(items);
        Info.Margin = new W.Thickness(greeting ? 18 : 14, 0, interactive ? 8 : 18, 0);
        Info.Measure(new W.Size(double.PositiveInfinity, 44));
        double width = Math.Ceiling(Info.DesiredSize.Width);
        bool expand = partial.Length > 0 && label == partial && width > 480;
        Drawer.Visibility = expand ? Visible : Collapsed;
        double height = 44;
        if (expand)
        {
            Heading.Text = status;
            Transcript.Text = partial;
            Drawer.Measure(new W.Size(480, double.PositiveInfinity));
            height += Math.Ceiling(Drawer.DesiredSize.Height);
        }
        if (width > 540 && interactive && !handsFree)
        {
            Actions(items, true);
            LowerActions.Margin = new W.Thickness(12, 0, 12, 10);
            LowerActions.Measure(new W.Size(540, double.PositiveInfinity));
            height += LowerActions.DesiredSize.Height;
        }
        else LowerActions.Margin = new W.Thickness(0);
        Present("overlay", Math.Clamp(width, greeting ? 166 : 136, notice == "" ? 480 : 540), height);
    }

    void Present(string side, double width, double height)
    {
        if (dragging) return;
        bool opening = !IsVisible;
        var handle = new WindowInteropHelper(this).EnsureHandle();
        if (side == "overlay")
        {
            const int transparent = 0x20; // WS_EX_TRANSPARENT: pass clicks through passive overlays.
            int style = GetWindowLongW(handle, -20);
            int desired = interactive ? style & ~transparent : style | transparent;
            if (style != desired) SetWindowLongW(handle, -20, desired);
        }
        double pad = Surface.Margin.Left;
        if (!opening && dock == side && Width == width + 2 * pad && Height == height + 2 * pad && !moved) return;
        moved = false;
        dock = side;
        var area = Screen.FromPoint(System.Windows.Forms.Cursor.Position).WorkingArea;
        Width = width + 2 * pad;
        Height = height + 2 * pad;
        var dpi = M.VisualTreeHelper.GetDpi(this);
        int w = (int)Math.Round(Width * dpi.DpiScaleX), h = (int)Math.Round(Height * dpi.DpiScaleY);
        int dx = (int)Math.Round((14 - pad) * dpi.DpiScaleX);
        int dy = (int)Math.Round(((side == "overlay" ? 82 : 14) - pad) * dpi.DpiScaleY);
        int x = side switch { "left" => area.Left + dx, "right" => area.Right - w - dx, _ => area.Left + (area.Width - w) / 2 };
        int y = side switch { "left" or "right" => area.Top + (area.Height - h) / 2, "top" => area.Top + dy, _ => area.Bottom - h - dy };
        SetWindowPos(handle, 0, x, y, w, h, 0x14); // SWP_NOACTIVATE | SWP_NOZORDER
        if (!opening) return;
        Show();
        if (W.SystemParameters.ClientAreaAnimation)
        {
            var pop = new DoubleAnimation(.88, 1, TimeSpan.FromMilliseconds(210))
            { EasingFunction = new BackEase { Amplitude = .45, EasingMode = EasingMode.EaseOut } };
            Pop.BeginAnimation(M.ScaleTransform.ScaleXProperty, pop);
            Pop.BeginAnimation(M.ScaleTransform.ScaleYProperty, pop);
        }
    }
}
