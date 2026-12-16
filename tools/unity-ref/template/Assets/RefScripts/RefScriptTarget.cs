// Dev-only: a component whose fields clips animate, so RefClipBindings can show how Unity binds
// script property curves (float, int, bool and the component's enabled state).
using UnityEngine;

public class RefScriptTarget : MonoBehaviour
{
    public float GlobalWeight;
    public int Count;
    public bool Flag;
    public Vector3 Offset;
}
