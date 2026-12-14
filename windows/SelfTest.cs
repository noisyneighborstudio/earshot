using System.Text.Json;
internal static partial class Program
{
    // Run without a hook, input injection, audio hardware or clipboard access.
    static int SelfTest()
    {
        Execute(JsonSerializer.Deserialize<JsonElement>("""["configure","rightOption",true]"""));
        if (trigger != Keys.F9 || !escape) return 1;
        var inputs = Characters("Å🚀");
        if (inputs.Length != 6 || inputs[1].Flags != 6 || inputs[4].Unicode != 0xde80) return 2;
        var test = JsonSerializer.Deserialize<JsonElement>("""["hud",{"visible":false},{"visible":true,"mode":"recording","title":"Voice note","elapsed":"0:05","detail":"","dock":"top","bars":[0,0,0.5,0,0]}]""");
        Execute(test);
        if (!pill.Visible || overlay.Visible) return 3;
        pill.Hide();
        return 0;
    }
}
