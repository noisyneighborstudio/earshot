using System.Diagnostics;
using System.IO;
using System.Media;
using System.Text;
using System.Text.Json;
using Microsoft.Win32;
using NAudio.CoreAudioApi;
using NAudio.CoreAudioApi.Interfaces;

// One companion per GUI process. Only the two inherited pipes carry commands
// and events. Closing the app closes stdin and tears down all capture devices.
internal static partial class Program
{
    static readonly Control dispatcher = new();
    static readonly Dictionary<long, SpeechSession> sessions = new();
    static readonly JsonSerializerOptions json = new() { PropertyNamingPolicy = JsonNamingPolicy.SnakeCaseLower };
    static readonly Hud overlay = new(), pill = new();

    [STAThread]
    static int Main(string[] args)
    {
        ApplicationConfiguration.Initialize();
        if (args is ["--test"]) return SelfTest(null);
        if (args is ["--test", var shots]) return SelfTest(shots);
        // A GUI executable has no console code page. Only use its redirected
        // standard handles, explicitly encoded as UTF-8 with no BOM.
        using var input = new StreamReader(Console.OpenStandardInput(), Encoding.UTF8);
        using var output = new StreamWriter(Console.OpenStandardOutput(), new UTF8Encoding(false)) { AutoFlush = true };
        Console.SetOut(output);
        dispatcher.CreateControl();
        InstallHook();
        Task.Run(async () =>
        {
            try
            {
                while (await input.ReadLineAsync() is string line)
                {
                    var request = JsonSerializer.Deserialize<JsonElement>(line);
                    dispatcher.BeginInvoke(() => Dispatch(request));
                }
            }
            finally { dispatcher.BeginInvoke(Application.ExitThread); }
        });
        Application.Run();
        foreach (var session in sessions.Values) session.Dispose();
        return 0;
    }

    internal static void Send(params object?[] message) => Console.WriteLine(JsonSerializer.Serialize(message, json));

    static void Dispatch(JsonElement request)
    {
        var id = request[0].GetInt64();
        var cmd = request[1];
        try
        {
            if (cmd[0].GetString() == "captions")
            {
                ReadCaptions(id, cmd[1].GetString()!, cmd[2].GetString()!, cmd[3].GetBoolean());
                return;
            }
            var result = Execute(cmd);
            if (id != 0) Send("reply", id, result);
        }
        catch (Exception e)
        {
            if (id != 0) Send("reply", id, null, e.Message);
            else if (cmd[0].GetString() is "start" or "finish")
            {
                Remove(cmd[1].GetInt64());
                Send("speech", cmd[1].GetInt64(), "error", e.Message);
            }
        }
    }

    static object? Execute(JsonElement args)
    {
        string Arg(int n) => args[n].GetString()!;
        switch (Arg(0))
        {
            case "configure":
                trigger = Arg(1) switch { "rightOption" => Keys.F9, "rightCommand" => Keys.F10, _ => Keys.F8 };
                escape = args[2].GetBoolean();
                break;
            case "start":
                var id = args[1].GetInt64();
                sessions[id] = new SpeechSession(id, Arg(2), args[3].GetBoolean(), args[4].GetBoolean(),
                    args.GetArrayLength() > 5 && args[5].GetBoolean(), () => dispatcher.BeginInvoke(() => Remove(id)));
                break;
            case "finish":
                if (sessions.TryGetValue(args[1].GetInt64(), out var session)) session.Finish();
                break;
            case "cancel": Remove(args[1].GetInt64()); break;
            case "hud":
                overlay.UpdateOverlay(args[1]);
                pill.UpdatePill(args[2]);
                break;
            case "languages":
                return System.Speech.Recognition.SpeechRecognitionEngine.InstalledRecognizers()
                    .Select(r => r.Culture.Name).ToArray();
            case "permissions":
                const string mic = @"\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";
                bool Allowed(string key) => (string?)Registry.GetValue(key, "Value", null) != "Deny";
                return new[] { Allowed("HKEY_LOCAL_MACHINE" + mic) && Allowed("HKEY_CURRENT_USER" + mic)
                    && Allowed("HKEY_CURRENT_USER" + mic + @"\NonPackaged"), hook != 0 };
            case "sound": (Arg(1) == "Tink" ? SystemSounds.Asterisk : SystemSounds.Beep).Play(); break;
            case "copy": Clipboard.SetText(Arg(1)); break;
            case "insert": return Insert(Arg(1));
            case "key": return Shortcut(Arg(1), args[2].Deserialize<int[]>()!);
            case "focus": return Focus(args[1].GetBoolean());
            case "menu": return InvokeMenu(args[1].GetInt32(), args[2].Deserialize<string[]>()!);
            case "calls": return Calls();
            case "scheme":
                using (var key = Registry.ClassesRoot.OpenSubKey(Arg(1))) return key?.GetValue("URL Protocol") != null;
            case "open": Process.Start(new ProcessStartInfo(Arg(1)) { UseShellExecute = true }); break;
            case "reveal":
                Process.Start(new ProcessStartInfo("explorer.exe") { ArgumentList = { "/select,", Arg(1) } });
                break;
            default: throw new InvalidOperationException("Unknown desktop command");
        }
        return true;
    }

    static void Remove(long id)
    {
        if (sessions.Remove(id, out var session)) session.Dispose();
    }

    static List<object> Calls()
    {
        var result = new List<object>();
        using var devices = new MMDeviceEnumerator();
        foreach (var device in devices.EnumerateAudioEndPoints(DataFlow.Capture, DeviceState.Active))
        using (device)
        {
            var sessions = device.AudioSessionManager.Sessions;
            for (int i = 0; i < sessions.Count; i++)
            {
                using var s = sessions[i];
                if (s.State != AudioSessionState.AudioSessionStateActive) continue;
                try
                {
                    using var p = Process.GetProcessById((int)s.GetProcessID);
                    var name = p.ProcessName;
                    var title = p.MainWindowTitle;
                    // Chromium captures in a utility process without a window.
                    if (name.ToLowerInvariant() is "chrome" or "msedge" or "firefox" or "brave")
                    {
                        foreach (var other in Process.GetProcessesByName(name))
                        using (other)
                        {
                            if (other.MainWindowTitle is { Length: > 0 } tab)
                                result.Add(new { pid = p.Id, name, title = tab });
                        }
                    }
                    else result.Add(new { pid = p.Id, name, title });
                }
                catch (Exception e) when (e is ArgumentException or InvalidOperationException) { } // process exited
            }
        }
        return result;
    }
}
