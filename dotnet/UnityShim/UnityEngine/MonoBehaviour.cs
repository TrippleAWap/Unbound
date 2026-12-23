using UnityShim.Assets;
using UnityShim.Yaml;

namespace UnityEngine;

public class MonoBehaviour : Behaviour, IScript
{
    private protected override YamlNode NewNode()
    {
        var made = base.NewNode();
        made.Add("m_EditorHideFlags", YamlNode.Scalar(0));
        made.Add("m_Script", Scripts.ReferenceTo(GetType()));
        made.Add("m_Name", YamlNode.Scalar(""));
        made.Add("m_EditorClassIdentifier", YamlNode.Scalar(""));
        return made;
    }

    void IScript.ReadFields() => ScriptFields.Read(this);
    bool IScript.WriteFields() => ScriptFields.Write(this);

    public Coroutine? StartCoroutine(System.Collections.IEnumerator routine) => null;
    public static void print(object message) => Debug.Log(message);
}

public class Coroutine { }

public class ScriptableObject : Object, IScript
{
    private protected override YamlNode NewNode()
    {
        var made = YamlNode.Map();
        made.Add("m_ObjectHideFlags", YamlNode.Scalar(0));
        made.Add("m_GameObject", YamlNode.Reference(null));
        made.Add("m_Enabled", YamlNode.Scalar(1));
        made.Add("m_EditorHideFlags", YamlNode.Scalar(0));
        made.Add("m_Script", Scripts.ReferenceTo(GetType()));
        made.Add("m_Name", YamlNode.Scalar(""));
        made.Add("m_EditorClassIdentifier", YamlNode.Scalar(""));
        return made;
    }

    public static T CreateInstance<T>() where T : ScriptableObject => (T)CreateInstance(typeof(T));
    public static ScriptableObject CreateInstance(Type type) => (ScriptableObject)Scripts.Construct(type);

    void IScript.ReadFields() => ScriptFields.Read(this);
    bool IScript.WriteFields() => ScriptFields.Write(this);
}
