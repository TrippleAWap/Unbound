using System.Reflection;
using UnityEngine;

namespace UnboundTools;

/// <summary>Turns off the parts of tools that draw with the graphics card, which the worker can't,
/// where the rest of the tool works without them.</summary>
internal static class UnsupportedSettings
{
    private sealed record Setting(string Component, string Field, string Consequence);

    private static readonly Setting[] Settings =
    [
        new("Anatawa12.AvatarOptimizer.TraceAndOptimize", "optimizeTexture",
            "Avatar Optimizer didn't pack textures together: that needs a graphics card. The rest of it ran"),
    ];

    public static void TurnOff(GameObject avatar, List<string> notes)
    {
        const BindingFlags Fields = BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic;
        foreach (var component in avatar.GetComponentsInChildren<MonoBehaviour>(true))
            foreach (var setting in Settings.Where(s => s.Component == component?.GetType().FullName))
            {
                if (component.GetType().GetField(setting.Field, Fields) is not { } field || field.GetValue(component) is not true)
                    continue;
                field.SetValue(component, false);
                notes.Add(setting.Consequence);
            }
    }
}
