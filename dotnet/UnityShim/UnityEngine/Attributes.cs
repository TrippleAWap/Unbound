#pragma warning disable CA1018, CA1813

namespace UnityEngine
{
    public sealed class SerializeField : Attribute { }
    public sealed class SerializeReference : Attribute { }
    public class PropertyAttribute : Attribute { public int order { get; set; } }
    public class TooltipAttribute(string tooltip) : PropertyAttribute { public readonly string tooltip = tooltip; }
    public class HeaderAttribute(string header) : PropertyAttribute { public readonly string header = header; }
    public class SpaceAttribute(float height) : PropertyAttribute
    {
        public readonly float height = height;
        public SpaceAttribute() : this(8) { }
    }
    public sealed class RangeAttribute(float min, float max) : PropertyAttribute { public readonly float min = min, max = max; }
    public sealed class MinAttribute(float min) : PropertyAttribute { public readonly float min = min; }
    public sealed class MultilineAttribute(int lines) : PropertyAttribute
    {
        public readonly int lines = lines;
        public MultilineAttribute() : this(3) { }
    }
    public sealed class TextAreaAttribute(int minLines, int maxLines) : PropertyAttribute
    {
        public readonly int minLines = minLines, maxLines = maxLines;
        public TextAreaAttribute() : this(3, 3) { }
    }
    public sealed class ColorUsageAttribute(bool showAlpha, bool hdr) : PropertyAttribute
    {
        public readonly bool showAlpha = showAlpha, hdr = hdr;
        public ColorUsageAttribute(bool showAlpha) : this(showAlpha, false) { }
    }
    public sealed class ContextMenuItemAttribute(string name, string function) : PropertyAttribute
    {
        public readonly string name = name, function = function;
    }
    public sealed class DelayedAttribute : PropertyAttribute { }
    public sealed class NonReorderableAttribute : PropertyAttribute { }
    public sealed class InspectorNameAttribute(string displayName) : PropertyAttribute { public readonly string displayName = displayName; }
    public sealed class HideInInspector : Attribute { }
    public sealed class ExecuteInEditMode : Attribute { }
    public sealed class ExecuteAlways : Attribute { }
    public sealed class DisallowMultipleComponent : Attribute { }
    public sealed class SelectionBaseAttribute : Attribute { }
    public sealed class PreferBinarySerialization : Attribute { }
    public sealed class DefaultExecutionOrder(int order) : Attribute { public int order { get; } = order; }
    public sealed class HelpURLAttribute(string url) : Attribute { public string URL { get; } = url; }
    public sealed class IconAttribute(string path) : Attribute { public string path { get; } = path; }
    public sealed class ContextMenu(string name) : Attribute { public readonly string menuItem = name; }
    public sealed class AddComponentMenu(string menuName) : Attribute
    {
        public AddComponentMenu(string menuName, int order) : this(menuName) => componentOrder = order;
        public string componentMenu { get; } = menuName;
        public int componentOrder { get; }
    }
    public sealed class CreateAssetMenuAttribute : Attribute
    {
        public string? menuName { get; set; }
        public string? fileName { get; set; }
        public int order { get; set; }
    }
    [AttributeUsage(AttributeTargets.Class, AllowMultiple = true)]
    public sealed class RequireComponent(params Type[] types) : Attribute
    {
        internal Type[] Types { get; } = types;
        public RequireComponent(Type type) : this([type]) { }
    }
    public enum RuntimeInitializeLoadType { AfterSceneLoad, BeforeSceneLoad, AfterAssembliesLoaded, BeforeSplashScreen, SubsystemRegistration }
    public sealed class RuntimeInitializeOnLoadMethodAttribute(RuntimeInitializeLoadType loadType) : Attribute
    {
        public RuntimeInitializeOnLoadMethodAttribute() : this(RuntimeInitializeLoadType.AfterSceneLoad) { }
        public RuntimeInitializeLoadType loadType { get; } = loadType;
    }

    public interface ISerializationCallbackReceiver
    {
        void OnBeforeSerialize();
        void OnAfterDeserialize();
    }
}

namespace UnityEngine.Serialization
{
    [AttributeUsage(AttributeTargets.Field, AllowMultiple = true)]
    public sealed class FormerlySerializedAsAttribute(string oldName) : Attribute { public string oldName { get; } = oldName; }
}

namespace UnityEngine.Scripting
{
    public class PreserveAttribute : Attribute { }
}

namespace UnityEngine.Scripting.APIUpdating
{
    [AttributeUsage(AttributeTargets.All)]
    public sealed class MovedFromAttribute(bool autoUpdateAPI, string? sourceNamespace = null, string? sourceAssembly = null, string? sourceClassName = null) : Attribute
    {
        public MovedFromAttribute(string sourceNamespace) : this(true, sourceNamespace) { }
        public bool IsAutomatic { get; } = autoUpdateAPI;
        public string? Namespace { get; } = sourceNamespace;
        public string? Assembly { get; } = sourceAssembly;
        public string? ClassName { get; } = sourceClassName;
    }
}

namespace JetBrains.Annotations
{
    public sealed class UsedImplicitlyAttribute : Attribute { }
    public sealed class PublicAPIAttribute : Attribute { }
    public sealed class NotNullAttribute : Attribute { }
    public sealed class CanBeNullAttribute : Attribute { }
    public sealed class ItemNotNullAttribute : Attribute { }
    public sealed class ItemCanBeNullAttribute : Attribute { }
    public sealed class PureAttribute : Attribute { }
    public sealed class MustUseReturnValueAttribute : Attribute { }
}
