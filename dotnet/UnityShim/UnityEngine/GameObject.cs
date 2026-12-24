using UnityShim.Yaml;

namespace UnityEngine;

public class GameObject : Object
{
    public GameObject() : this("New Game Object") { }

    public GameObject(string name)
    {
        this.name = name;
        SceneManagement.SceneManager.Scene.Add(this);
        AddComponent<Transform>();
    }

    public GameObject(string name, params Type[] components) : this(name)
    {
        foreach (var type in components)
            AddComponent(type);
    }

    private protected override YamlNode NewNode()
    {
        var made = base.NewNode();
        made.Add("serializedVersion", YamlNode.Scalar(6));
        made.Add("m_Component", YamlNode.Sequence());
        made.Add("m_Layer", YamlNode.Scalar(0));
        made.Add("m_TagString", YamlNode.Scalar("Untagged"));
        made.Add("m_Icon", YamlNode.Reference(null));
        made.Add("m_NavMeshLayer", YamlNode.Scalar(0));
        made.Add("m_StaticEditorFlags", YamlNode.Scalar(0));
        made.Add("m_IsActive", YamlNode.Scalar(1));
        return made;
    }

    private IEnumerable<Component> Components =>
        Node.SequenceAt("m_Component").Items.ToArray()
            .Select(i => Resolve<Component>(i.Entries.FirstOrDefault().Value))
            .OfType<Component>();

    public Transform transform => GetComponent<Transform>()!;
    public GameObject gameObject => this;
    public SceneManagement.Scene scene => SceneManagement.SceneManager.GetActiveScene();

    public bool activeSelf => Node.Bool("m_IsActive");
    public bool activeInHierarchy
    {
        get
        {
            for (var t = transform; t != null; t = t.parent)
                if (!t.gameObject.activeSelf)
                    return false;
            return true;
        }
    }
    public void SetActive(bool value) => SetField("m_IsActive", YamlNode.Scalar(value));

    public string tag
    {
        get => Node.String("m_TagString");
        set => SetField("m_TagString", YamlNode.Scalar(value));
    }
    public bool CompareTag(string other) => tag == other;

    public int layer
    {
        get => Node.Int("m_Layer");
        set => SetField("m_Layer", YamlNode.Scalar(value));
    }

    public T AddComponent<T>() where T : Component => (T)AddComponent(typeof(T));

    public Component AddComponent(Type type)
    {
        foreach (var needed in type.GetCustomAttributes(typeof(RequireComponent), true).Cast<RequireComponent>().SelectMany(r => r.Types))
            if (GetComponent(needed) == null)
                AddComponent(needed);
        var made = (Component)UnityShim.Assets.Scripts.Construct(type);
        made.SetReference("m_GameObject", this);
        File?.Add(made);
        var entry = YamlNode.Map();
        entry.Add("component", YamlNode.Reference(made));
        Node.SequenceAt("m_Component").Items.Add(entry);
        MarkDirty();
        return made;
    }

    internal void Adopt(Component component)
    {
        component.gameObject.Forget(component);
        component.SetReference("m_GameObject", this);
        var entry = YamlNode.Map();
        entry.Add("component", YamlNode.Reference(component));
        Node.SequenceAt("m_Component").Items.Add(entry);
        MarkDirty();
    }

    internal void Forget(Component component)
    {
        Node.SequenceAt("m_Component").Items
            .RemoveAll(i => ReferenceEquals(i.Entries.FirstOrDefault().Value?.Target, component));
        MarkDirty();
    }

    public Component? GetComponent(Type type) => Components.FirstOrDefault(type.IsInstanceOfType);
    public T? GetComponent<T>() => Components.OfType<T>().FirstOrDefault();
    public bool TryGetComponent<T>(out T? component) => (component = GetComponent<T>()) is not null;
    public bool TryGetComponent(Type type, out Component? component) => (component = GetComponent(type)) is not null;
    public T[] GetComponents<T>() => Components.OfType<T>().ToArray();
    public Component[] GetComponents(Type type) => Components.Where(type.IsInstanceOfType).ToArray();
    public void GetComponents<T>(List<T> results)
    {
        results.Clear();
        results.AddRange(Components.OfType<T>());
    }
    public void GetComponents(Type type, List<Component> results)
    {
        results.Clear();
        results.AddRange(Components.Where(type.IsInstanceOfType));
    }

    private IEnumerable<GameObject> Hierarchy(bool includeInactive)
    {
        if (!includeInactive && !activeSelf)
            yield break;
        yield return this;
        foreach (Transform child in transform)
            foreach (var below in child.gameObject.Hierarchy(includeInactive))
                yield return below;
    }

    private IEnumerable<GameObject> Ancestry(bool includeInactive)
    {
        for (var t = transform; t != null; t = t.parent)
            if (includeInactive || t.gameObject.activeInHierarchy)
                yield return t.gameObject;
    }

    public T[] GetComponentsInChildren<T>() => GetComponentsInChildren<T>(false);
    public T[] GetComponentsInChildren<T>(bool includeInactive) =>
        Hierarchy(includeInactive).SelectMany(o => o.Components.OfType<T>()).ToArray();
    public void GetComponentsInChildren<T>(bool includeInactive, List<T> results)
    {
        results.Clear();
        results.AddRange(GetComponentsInChildren<T>(includeInactive));
    }
    public Component[] GetComponentsInChildren(Type type) => GetComponentsInChildren(type, false);
    public Component[] GetComponentsInChildren(Type type, bool includeInactive) =>
        Hierarchy(includeInactive).SelectMany(o => o.GetComponents(type)).ToArray();
    public T? GetComponentInChildren<T>() => GetComponentInChildren<T>(false);
    public T? GetComponentInChildren<T>(bool includeInactive) =>
        Hierarchy(includeInactive).SelectMany(o => o.Components.OfType<T>()).FirstOrDefault();

    public T[] GetComponentsInParent<T>() => GetComponentsInParent<T>(false);
    public T[] GetComponentsInParent<T>(bool includeInactive) =>
        Ancestry(includeInactive).SelectMany(o => o.Components.OfType<T>()).ToArray();
    public T? GetComponentInParent<T>() => GetComponentInParent<T>(false);
    public T? GetComponentInParent<T>(bool includeInactive) =>
        Ancestry(includeInactive).SelectMany(o => o.Components.OfType<T>()).FirstOrDefault();

    private protected override void OnDestroying()
    {
        foreach (var child in transform.Cast<Transform>().ToList())
            DestroyImmediate(child.gameObject);
        transform.LeaveParent();
        foreach (var component in Components.ToList())
        {
            component.File?.Remove(component);
            component.MarkDestroyed();
        }
    }
}
