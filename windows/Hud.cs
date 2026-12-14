using System.Text.Json;
using System.Drawing.Drawing2D;

internal sealed class Hud : Form
{
    readonly Label title = new() { AutoEllipsis = true, TextAlign = ContentAlignment.MiddleLeft };
    readonly FlowLayoutPanel actions = new() { AutoSize = true, WrapContents = false };
    readonly System.Windows.Forms.Timer splash = new() { Interval = 2400 };
    string lastButtons = "";
    double level;
    protected override bool ShowWithoutActivation => true;
    protected override CreateParams CreateParams
    {
        get { var p = base.CreateParams; p.ExStyle |= 0x08000080; return p; } // no activate, tool window
    }

    public Hud()
    {
        FormBorderStyle = FormBorderStyle.None;
        StartPosition = FormStartPosition.Manual;
        TopMost = true;
        ShowInTaskbar = false;
        BackColor = Color.FromArgb(29, 31, 36);
        ForeColor = Color.White;
        Font = new Font("Segoe UI", 10);
        DoubleBuffered = true;
        Controls.AddRange([title, actions]);
        splash.Tick += (_, _) => { splash.Stop(); Program.Send("action", "splash_done", ""); };
    }

    public void UpdateOverlay(JsonElement s)
    {
        if (!s.GetProperty("visible").GetBoolean()) { Hide(); return; }
        string Get(string name) => s.GetProperty(name).GetString()!;
        bool Has(string name) => s.GetProperty(name).GetBoolean();
        var text = Get("notice_text");
        if (Has("is_greeting") && text == "")
        {
            text = "Earshot is on  ·  " + Get("hotkey_short");
            splash.Start();
        }
        else if (text == "") text = Get("phase") == "processing" ? "Processing…" :
            Get("partial") != "" ? Get("partial") : Has("is_command") ? "Listening for a command…" : "Listening…";
        List<(string, string, string)> buttons = [];
        if (Get("offer_phrase") != "") buttons.Add(("Remember", "overlay_remember", ""));
        if (Has("has_edit")) buttons.Add(("Edit", "overlay_edit", ""));
        if (Has("has_learned_undo")) buttons.Add(("Undo", "overlay_undo_learned", ""));
        int i = 0;
        foreach (var option in s.GetProperty("options").EnumerateArray())
            buttons.Add((option.GetString()!, "overlay_choose", (i++).ToString()));
        if (i != 0) buttons.Add(("Dismiss", "overlay_dismiss_question", ""));
        Present(text, s, "overlay", buttons);
    }

    public void UpdatePill(JsonElement s)
    {
        if (!s.GetProperty("visible").GetBoolean()) { Hide(); return; }
        string Get(string name) => s.GetProperty(name).GetString()!;
        List<(string, string, string)> buttons = [];
        string text = Get("detail");
        if (Get("mode") == "callPrompt")
        {
            text = "Record " + Get("call_platform") + "?";
            buttons.Add(("Record", "record_start", "call"));
            buttons.Add(("Dismiss", "dismiss_call_prompt", ""));
        }
        else if (Get("mode") == "recording")
        {
            text = Get("elapsed") + "  " + Get("title");
            buttons.Add(("Stop", "record_stop", ""));
        }
        if (ContextMenuStrip == null)
        {
            ContextMenuStrip = new ContextMenuStrip();
            foreach (var side in new[] { "Top", "Bottom", "Left", "Right" })
                ContextMenuStrip.Items.Add(side, null, (_, _) => Program.Send("action", "set_pill_dock", side.ToLowerInvariant()));
        }
        Present(text, s, Get("dock"), buttons);
    }

    void Present(string text, JsonElement state, string dock, List<(string, string, string)> buttons)
    {
        var signature = string.Join("|", buttons);
        if (signature != lastButtons)
        {
            lastButtons = signature;
            while (actions.Controls.Count > 0) actions.Controls[0].Dispose();
            foreach (var (label, action, arg) in buttons)
            {
                var button = new Button { Text = label, AutoSize = true, FlatStyle = FlatStyle.Flat, BackColor = Color.DarkSlateBlue };
                button.Click += (_, _) => Program.Send("action", action, arg);
                actions.Controls.Add(button);
            }
        }
        title.Text = text;
        var area = Screen.FromPoint(Cursor.Position).WorkingArea;
        var width = Math.Min(area.Width, Math.Clamp(TextRenderer.MeasureText(text, Font).Width + 86, 244, 500) + actions.PreferredSize.Width);
        var height = Math.Max(52, actions.PreferredSize.Height + 12);
        if (Size != new Size(width, height) || Region == null)
        {
            Size = new Size(width, height);
            using var shape = new GraphicsPath();
            shape.AddRoundedRectangle(ClientRectangle, new Size(20, 20));
            Region = new Region(shape);
        }
        actions.Location = new Point(width - actions.PreferredSize.Width - 12, (height - actions.PreferredSize.Height) / 2);
        title.SetBounds(48, 2, Math.Max(1, actions.Left - 56), height - 4);
        Location = new Point(dock switch { "left" => area.Left + 16, "right" => area.Right - width - 16, _ => area.Left + (area.Width - width) / 2 },
            dock switch { "top" => area.Top + 16, "left" or "right" => area.Top + (area.Height - height) / 2,
                "overlay" => area.Bottom - height - 88, _ => area.Bottom - height - 16 });
        level = state.GetProperty("bars")[2].GetDouble();
        if (!Visible) Show();
        Invalidate();
    }

    protected override void OnPaint(PaintEventArgs e)
    {
        base.OnPaint(e);
        for (int i = 0; i < 5; i++)
        {
            int h = 4 + (int)(level * (24 - Math.Abs(i - 2) * 8));
            e.Graphics.FillRectangle(Brushes.MediumSpringGreen, 14 + i * 5, (Height - h) / 2, 3, h);
        }
    }
}
