// Tools name these in signatures; nothing is ever drawn.
namespace UnityEngine
{
    public class GUIContent
    {
        public static GUIContent none { get; } = new();
        public GUIContent() { }
        public GUIContent(string text) => this.text = text;
        public GUIContent(string text, string tooltip) : this(text) => this.tooltip = tooltip;
        public GUIContent(GUIContent source) : this(source.text, source.tooltip) => image = source.image;
        public string text { get; set; } = "";
        public string tooltip { get; set; } = "";
        public Texture? image { get; set; }
    }

    public class GUIStyle { }
    public class GUILayoutOption { }
    public class GUISkin : ScriptableObject { }
    public class Event
    {
        public static Event? current => null;
    }

    public static class GUI
    {
        public static string GetNameOfFocusedControl() => "";
    }

    public static class GUIUtility
    {
        public static string systemCopyBuffer { get; set; } = "";
    }
}

namespace UnityEditor
{
    public static class EditorGUIUtility
    {
        public static bool isProSkin => true;
        public static string systemCopyBuffer { get; set; } = "";
        public static float singleLineHeight => 18;
        public static UnityEngine.GUIContent IconContent(string name) => new();
        public static UnityEngine.GUIContent TrTextContent(string text, string? tooltip = null) => new(text, tooltip ?? "");
        public static void PingObject(UnityEngine.Object target) { }
    }

    public class EditorWindow : UnityEngine.ScriptableObject { }
    public class PropertyDrawer { }
    public class DecoratorDrawer { }
    public class GenericMenu { }
}
