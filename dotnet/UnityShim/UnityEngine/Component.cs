using UnityShim.Yaml;

namespace UnityEngine;

public class Component : Object
{
    private protected override YamlNode NewNode()
    {
        var made = YamlNode.Map();
        made.Add("m_ObjectHideFlags", YamlNode.Scalar(0));
        made.Add("m_GameObject", YamlNode.Reference(null));
        return made;
    }

    public GameObject gameObject => GetReference<GameObject>("m_GameObject")!;
    public Transform transform => gameObject.transform;

    public override string name
    {
        get => gameObject is { } owner ? owner.name : "";
        set => gameObject.name = value;
    }

    public string tag
    {
        get => gameObject.tag;
        set => gameObject.tag = value;
    }
    public bool CompareTag(string other) => gameObject.CompareTag(other);

    public T? GetComponent<T>() => gameObject.GetComponent<T>();
    public Component? GetComponent(Type type) => gameObject.GetComponent(type);
    public bool TryGetComponent<T>(out T? component) => gameObject.TryGetComponent(out component);
    public bool TryGetComponent(Type type, out Component? component) => gameObject.TryGetComponent(type, out component);
    public T[] GetComponents<T>() => gameObject.GetComponents<T>();
    public Component[] GetComponents(Type type) => gameObject.GetComponents(type);
    public void GetComponents<T>(List<T> results) => gameObject.GetComponents(results);
    public void GetComponents(Type type, List<Component> results) => gameObject.GetComponents(type, results);
    public T[] GetComponentsInChildren<T>() => gameObject.GetComponentsInChildren<T>();
    public T[] GetComponentsInChildren<T>(bool includeInactive) => gameObject.GetComponentsInChildren<T>(includeInactive);
    public Component[] GetComponentsInChildren(Type type, bool includeInactive) =>
        gameObject.GetComponentsInChildren(type, includeInactive);
    public T? GetComponentInChildren<T>() => gameObject.GetComponentInChildren<T>();
    public T? GetComponentInChildren<T>(bool includeInactive) => gameObject.GetComponentInChildren<T>(includeInactive);
    public T[] GetComponentsInParent<T>() => gameObject.GetComponentsInParent<T>();
    public T[] GetComponentsInParent<T>(bool includeInactive) => gameObject.GetComponentsInParent<T>(includeInactive);
    public T? GetComponentInParent<T>() => gameObject.GetComponentInParent<T>();
    public T? GetComponentInParent<T>(bool includeInactive) => gameObject.GetComponentInParent<T>(includeInactive);

    private protected override void OnDestroying() => gameObject?.Forget(this);
}

public class Behaviour : Component
{
    private protected override YamlNode NewNode()
    {
        var made = base.NewNode();
        made.Add("m_Enabled", YamlNode.Scalar(1));
        return made;
    }

    public bool enabled
    {
        get => Node.Bool("m_Enabled");
        set => SetField("m_Enabled", YamlNode.Scalar(value));
    }
    public bool isActiveAndEnabled => enabled && gameObject.activeInHierarchy;
}
