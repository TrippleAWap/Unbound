using System.Collections;
using UnityShim.Yaml;

namespace UnityEngine;

public enum Space { World, Self }

public class Transform : Component, IEnumerable
{
    private protected override YamlNode NewNode()
    {
        var made = base.NewNode();
        made.Add("serializedVersion", YamlNode.Scalar(2));
        made.Add("m_LocalRotation", YamlValues.Of(Quaternion.identity));
        made.Add("m_LocalPosition", YamlValues.Of(Vector3.zero));
        made.Add("m_LocalScale", YamlValues.Of(Vector3.one));
        made.Add("m_ConstrainProportionsScale", YamlNode.Scalar(0));
        made.Add("m_Children", YamlNode.Sequence());
        made.Add("m_Father", YamlNode.Reference(null));
        made.Add("m_LocalEulerAnglesHint", YamlValues.Of(Vector3.zero));
        return made;
    }

    public Vector3 localPosition
    {
        get => YamlValues.Vector3(Node.Find("m_LocalPosition"));
        set => SetField("m_LocalPosition", YamlValues.Of(value));
    }

    public Quaternion localRotation
    {
        get => YamlValues.Quaternion(Node.Find("m_LocalRotation"));
        set => SetField("m_LocalRotation", YamlValues.Of(value));
    }

    public Vector3 localScale
    {
        get => YamlValues.Vector3(Node.Find("m_LocalScale"));
        set => SetField("m_LocalScale", YamlValues.Of(value));
    }

    public Vector3 localEulerAngles
    {
        get => localRotation.eulerAngles;
        set => localRotation = Quaternion.Euler(value);
    }

    public Vector3 eulerAngles
    {
        get => rotation.eulerAngles;
        set => rotation = Quaternion.Euler(value);
    }

    private Matrix4x4 LocalMatrix => Matrix4x4.TRS(localPosition, localRotation, localScale);
    public Matrix4x4 localToWorldMatrix => parent is { } p ? p.localToWorldMatrix * LocalMatrix : LocalMatrix;
    public Matrix4x4 worldToLocalMatrix => localToWorldMatrix.inverse;

    public Vector3 position
    {
        get => localToWorldMatrix.GetColumn(3);
        set => localPosition = parent is { } p ? p.InverseTransformPoint(value) : value;
    }

    public Quaternion rotation
    {
        get => parent is { } p ? p.rotation * localRotation : localRotation;
        set => localRotation = parent is { } p ? Quaternion.Inverse(p.rotation) * value : value;
    }

    public Vector3 lossyScale
    {
        get
        {
            var scale = Matrix4x4.Rotate(Quaternion.Inverse(rotation)) * localToWorldMatrix;
            return new(scale.m00, scale.m11, scale.m22);
        }
    }

    public Vector3 forward => rotation * Vector3.forward;
    public Vector3 up => rotation * Vector3.up;
    public Vector3 right => rotation * Vector3.right;
    public Vector3 TransformPoint(Vector3 point) => localToWorldMatrix.MultiplyPoint3x4(point);
    public Vector3 InverseTransformPoint(Vector3 point) => worldToLocalMatrix.MultiplyPoint3x4(point);
    public Vector3 TransformVector(Vector3 vector) => localToWorldMatrix.MultiplyVector(vector);
    public Vector3 InverseTransformVector(Vector3 vector) => worldToLocalMatrix.MultiplyVector(vector);
    public Vector3 TransformDirection(Vector3 direction) => rotation * direction;
    public Vector3 InverseTransformDirection(Vector3 direction) => Quaternion.Inverse(rotation) * direction;

    public void SetPositionAndRotation(Vector3 position, Quaternion rotation)
    {
        this.position = position;
        this.rotation = rotation;
    }

    public void Rotate(Vector3 axis, float angle) => Rotate(axis, angle, Space.Self);
    public void Rotate(Vector3 axis, float angle, Space relativeTo) => Turn(Quaternion.AngleAxis(angle, axis), relativeTo);
    public void Rotate(Vector3 eulers) => Rotate(eulers, Space.Self);
    public void Rotate(Vector3 eulers, Space relativeTo) => Turn(Quaternion.Euler(eulers), relativeTo);

    private void Turn(Quaternion turn, Space relativeTo)
    {
        if (relativeTo == Space.Self)
            localRotation *= turn;
        else
            rotation = turn * rotation;
    }

    public void SetLocalPositionAndRotation(Vector3 position, Quaternion rotation)
    {
        localPosition = position;
        localRotation = rotation;
    }

    private List<YamlNode> ChildReferences => Node.SequenceAt("m_Children").Items;

    public Transform? parent
    {
        get => GetReference<Transform>("m_Father");
        set => SetParent(value);
    }
    public Transform root => parent is { } p ? p.root : this;
    public int childCount => ChildReferences.Count;
    public Transform GetChild(int index) => Resolve<Transform>(ChildReferences[index])!;

    public void SetParent(Transform? parent) => SetParent(parent, true);

    public void SetParent(Transform? parent, bool worldPositionStays)
    {
        var (place, turn, scale) = (position, rotation, lossyScale);
        LeaveParent();
        SetReference("m_Father", parent);
        if (parent != null)
        {
            parent.ChildReferences.Add(YamlNode.Reference(this));
            parent.MarkDirty();
        }
        if (!worldPositionStays)
            return;
        position = place;
        rotation = turn;
        var above = parent != null ? parent.lossyScale : Vector3.one;
        localScale = new(Over(scale.x, above.x), Over(scale.y, above.y), Over(scale.z, above.z));
    }

    private static float Over(float scale, float parent) => parent == 0 ? 0 : scale / parent;

    internal void LeaveParent()
    {
        if (parent is not { } above)
            return;
        above.ChildReferences.RemoveAll(c => ReferenceEquals(above.Resolve<Transform>(c), this));
        above.MarkDirty();
    }

    public int GetSiblingIndex() =>
        parent is { } above ? above.ChildReferences.FindIndex(c => ReferenceEquals(above.Resolve<Transform>(c), this)) : 0;

    public void SetSiblingIndex(int index)
    {
        if (parent is not { } above)
            return;
        LeaveParent();
        above.ChildReferences.Insert(Math.Clamp(index, 0, above.childCount), YamlNode.Reference(this));
    }
    public void SetAsFirstSibling() => SetSiblingIndex(0);
    public void SetAsLastSibling() => SetSiblingIndex(int.MaxValue);

    public bool IsChildOf(Transform other)
    {
        for (var t = this; t != null; t = t.parent)
            if (t == other)
                return true;
        return false;
    }

    public Transform? Find(string path)
    {
        var found = this;
        foreach (var name in path.Split('/', StringSplitOptions.RemoveEmptyEntries))
        {
            found = found.Cast<Transform>().FirstOrDefault(c => c.name == name);
            if (found is null)
                return null;
        }
        return found;
    }

    public IEnumerator GetEnumerator() =>
        ChildReferences.ToArray().Select(c => Resolve<Transform>(c)).OfType<Transform>().GetEnumerator();
}

public class RectTransform : Transform { }
