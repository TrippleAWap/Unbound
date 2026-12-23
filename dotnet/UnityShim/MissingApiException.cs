namespace UnityShim;

/// <summary>Thrown by the parts of a tool that use something of Unity's the shim doesn't have.</summary>
public sealed class MissingApiException(string message) : NotSupportedException(message);
