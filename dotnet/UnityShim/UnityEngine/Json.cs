using System.Runtime.CompilerServices;
using System.Text.Json;
using System.Text.Json.Serialization;
using System.Text.Json.Serialization.Metadata;
using UnityShim.Assets;

namespace UnityEngine
{
    /// <summary>Saves and reads fields as Unity does: only those it would save with the object.</summary>
    public static class JsonUtility
    {
        private static readonly JsonSerializerOptions Compact = Options(isIndented: false);
        private static readonly JsonSerializerOptions Pretty = Options(isIndented: true);

        private static JsonSerializerOptions Options(bool isIndented) => new()
        {
            WriteIndented = isIndented,
            NumberHandling = JsonNumberHandling.AllowNamedFloatingPointLiterals,
            TypeInfoResolver = new DefaultJsonTypeInfoResolver { Modifiers = { UseSavedFields } },
        };

        private static void UseSavedFields(JsonTypeInfo type)
        {
            if (type.Kind != JsonTypeInfoKind.Object)
                return;
            type.Properties.Clear();
            if (type.CreateObject is null)
                type.CreateObject = () => RuntimeHelpers.GetUninitializedObject(type.Type);
            // Assets are named by numbers that mean nothing outside the editor's session.
            foreach (var field in ScriptFields.SavedFields(type.Type).Where(f => !typeof(Object).IsAssignableFrom(f.FieldType)))
            {
                var property = type.CreateJsonPropertyInfo(field.FieldType, field.Name);
                property.Get = field.GetValue;
                property.Set = field.SetValue;
                type.Properties.Add(property);
            }
        }

        public static string ToJson(object value) => ToJson(value, false);
        public static string ToJson(object value, bool prettyPrint) =>
            JsonSerializer.Serialize(value, value.GetType(), prettyPrint ? Pretty : Compact);
        public static T? FromJson<T>(string json) => (T?)FromJson(json, typeof(T));
        public static object? FromJson(string json, Type type) =>
            string.IsNullOrWhiteSpace(json) ? null : JsonSerializer.Deserialize(json, type, Compact);

        public static void FromJsonOverwrite(string json, object target)
        {
            using var document = JsonDocument.Parse(json);
            foreach (var field in ScriptFields.SavedFields(target.GetType()))
                if (document.RootElement.TryGetProperty(field.Name, out var value) && !typeof(Object).IsAssignableFrom(field.FieldType))
                    field.SetValue(target, value.Deserialize(field.FieldType, Compact));
        }
    }
}

namespace UnityEditor
{
    public static class EditorJsonUtility
    {
        public static string ToJson(object value) => UnityEngine.JsonUtility.ToJson(value);
        public static string ToJson(object value, bool prettyPrint) => UnityEngine.JsonUtility.ToJson(value, prettyPrint);
        public static void FromJsonOverwrite(string json, object target) => UnityEngine.JsonUtility.FromJsonOverwrite(json, target);
    }
}
