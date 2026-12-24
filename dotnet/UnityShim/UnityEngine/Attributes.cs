#pragma warning disable CA1018, CA1813

namespace UnityEngine
{
    public sealed class SerializeField : Attribute { }
    public sealed class SerializeReference : Attribute { }
    public class PropertyAttribute : Attribute { public int order { get; set; } }
    public class TooltipAttribute(string tooltip) : PropertyAttribute { public readonly string tooltip = tooltip; }
    [AttributeUsage(AttributeTargets.Field, AllowMultiple = true)]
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
    public sealed class RequireComponent(Type first, Type? second, Type? third) : Attribute
    {
        public RequireComponent(Type required) : this(required, null, null) { }
        public RequireComponent(Type first, Type second) : this(first, second, null) { }
        public Type? m_Type0 = first, m_Type1 = second, m_Type2 = third;
        internal IEnumerable<Type> Types => new[] { m_Type0, m_Type1, m_Type2 }.OfType<Type>();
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
    [Flags]
    public enum ImplicitUseKindFlags
    {
        Default = 7, Access = 1, Assign = 2, InstantiatedWithFixedConstructorSignature = 4,
        InstantiatedNoFixedConstructorSignature = 8,
    }
    [Flags]
    public enum ImplicitUseTargetFlags { Default = 1, Itself = 1, Members = 2, WithInheritors = 4, WithMembers = 3 }

    public sealed class UsedImplicitlyAttribute(ImplicitUseKindFlags kinds, ImplicitUseTargetFlags targets) : Attribute
    {
        public UsedImplicitlyAttribute() : this(ImplicitUseKindFlags.Default, ImplicitUseTargetFlags.Default) { }
        public UsedImplicitlyAttribute(ImplicitUseKindFlags kinds) : this(kinds, ImplicitUseTargetFlags.Default) { }
        public UsedImplicitlyAttribute(ImplicitUseTargetFlags targets) : this(ImplicitUseKindFlags.Default, targets) { }
        public ImplicitUseKindFlags UseKindFlags { get; } = kinds;
        public ImplicitUseTargetFlags TargetFlags { get; } = targets;
    }
    public sealed class MeansImplicitUseAttribute(ImplicitUseKindFlags kinds, ImplicitUseTargetFlags targets) : Attribute
    {
        public MeansImplicitUseAttribute() : this(ImplicitUseKindFlags.Default, ImplicitUseTargetFlags.Default) { }
        public MeansImplicitUseAttribute(ImplicitUseKindFlags kinds) : this(kinds, ImplicitUseTargetFlags.Default) { }
        public MeansImplicitUseAttribute(ImplicitUseTargetFlags targets) : this(ImplicitUseKindFlags.Default, targets) { }
        public ImplicitUseKindFlags UseKindFlags { get; } = kinds;
        public ImplicitUseTargetFlags TargetFlags { get; } = targets;
    }
    [AttributeUsage(AttributeTargets.Class, AllowMultiple = true)]
    public sealed class BaseTypeRequiredAttribute(Type baseType) : Attribute { public Type BaseType { get; } = baseType; }
    public sealed class PublicAPIAttribute : Attribute { }
    public sealed class NotNullAttribute : Attribute { }
    public sealed class CanBeNullAttribute : Attribute { }
    public sealed class ItemNotNullAttribute : Attribute { }
    public sealed class ItemCanBeNullAttribute : Attribute { }
    public sealed class PureAttribute : Attribute { }
    public sealed class MustUseReturnValueAttribute : Attribute { }
}
