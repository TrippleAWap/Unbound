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

    /// <summary>A window that never opens.</summary>
    public class EditorWindow : UnityEngine.ScriptableObject
    {
        public static EditorWindow? focusedWindow => null;
        public static EditorWindow? mouseOverWindow => null;
        public UnityEngine.Rect position { get; set; }
        public UnityEngine.GUIContent titleContent { get; set; } = new();
        public UnityEngine.Vector2 minSize { get; set; }
        public UnityEngine.Vector2 maxSize { get; set; }
        public void Show() { }
        public void ShowPopup() { }
        public void ShowUtility() { }
        public void Focus() { }
        public void Repaint() { }
        public void Close() { }
    }

    public enum MessageType { None, Info, Warning, Error }
    public class PropertyDrawer { }
    public class DecoratorDrawer { }
    public class GenericMenu
    {
        public delegate void MenuFunction();
        public void AddItem(UnityEngine.GUIContent content, bool on, MenuFunction func) { }
        public void AddSeparator(string path) { }
    }
}
