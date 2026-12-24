using UnityEngine;

namespace UnityEditorInternal;

public static class ComponentUtility
{
    private static bool MoveComponentToGameObject(Component component, GameObject targetGameObject)
    {
        targetGameObject.Adopt(component);
        return true;
    }
}
