namespace UnityEngine.Events;

public delegate void UnityAction();
public delegate void UnityAction<T0>(T0 arg0);
public delegate void UnityAction<T0, T1>(T0 arg0, T1 arg1);
public delegate void UnityAction<T0, T1, T2>(T0 arg0, T1 arg1, T2 arg2);

public abstract class UnityEventBase
{
    public void RemoveAllListeners() => Forget();
    private protected abstract void Forget();
}

[Serializable]
public class UnityEvent : UnityEventBase
{
    private UnityAction? listeners;
    public void AddListener(UnityAction call) => listeners += call;
    public void RemoveListener(UnityAction call) => listeners -= call;
    public void Invoke() => listeners?.Invoke();
    private protected override void Forget() => listeners = null;
}

[Serializable]
public class UnityEvent<T0> : UnityEventBase
{
    private UnityAction<T0>? listeners;
    public void AddListener(UnityAction<T0> call) => listeners += call;
    public void RemoveListener(UnityAction<T0> call) => listeners -= call;
    public void Invoke(T0 arg0) => listeners?.Invoke(arg0);
    private protected override void Forget() => listeners = null;
}
