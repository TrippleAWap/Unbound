namespace UnityEngine
{
    public class UnityException : SystemException
    {
        public UnityException() { }
        public UnityException(string message) : base(message) { }
        public UnityException(string message, Exception inner) : base(message, inner) { }
    }

    public class MissingComponentException : SystemException
    {
        public MissingComponentException() { }
        public MissingComponentException(string message) : base(message) { }
    }

    public interface ILogHandler
    {
        void LogFormat(LogType logType, Object? context, string format, params object[] args);
        void LogException(Exception exception, Object? context);
    }

    public interface ILogger : ILogHandler
    {
        ILogHandler logHandler { get; set; }
        bool logEnabled { get; set; }
        LogType filterLogType { get; set; }
        void Log(LogType logType, object message);
        void Log(LogType logType, object message, Object? context);
    }

    internal sealed class SinkHandler : ILogHandler
    {
        public void LogFormat(LogType logType, Object? context, string format, params object[] args) =>
            Debug.Sink(logType, string.Format(format, args));
        public void LogException(Exception exception, Object? context) => Debug.Sink(LogType.Exception, exception.ToString());
    }

    public class Logger(ILogHandler handler) : ILogger
    {
        public ILogHandler logHandler { get; set; } = handler;
        public bool logEnabled { get; set; } = true;
        public LogType filterLogType { get; set; } = LogType.Log;
        public void Log(LogType logType, object message) => Log(logType, message, null);
        public void Log(LogType logType, object message, Object? context) => LogFormat(logType, context, "{0}", message);
        public void LogFormat(LogType logType, Object? context, string format, params object[] args)
        {
            if (logEnabled)
                logHandler.LogFormat(logType, context, format, args);
        }
        public void LogException(Exception exception, Object? context)
        {
            if (logEnabled)
                logHandler.LogException(exception, context);
        }
    }
}

namespace UnityEngine.Assertions
{
    public class AssertionException(string message, string? userMessage) : Exception(userMessage is null ? message : $"{userMessage}\n{message}");

    public static class Assert
    {
        private static void Check(bool holds, string failure, string? message)
        {
            if (!holds)
                throw new AssertionException(failure, message);
        }

        public static void IsTrue(bool condition, string? message = null) => Check(condition, "Value was False", message);
        public static void IsFalse(bool condition, string? message = null) => Check(!condition, "Value was True", message);
        public static void IsNull<T>(T value, string? message = null) where T : class => Check(IsNothing(value), "Value was not Null", message);
        public static void IsNotNull<T>(T value, string? message = null) where T : class => Check(!IsNothing(value), "Value was Null", message);
        public static void AreEqual<T>(T expected, T actual, string? message = null) =>
            Check(EqualityComparer<T>.Default.Equals(expected, actual), $"Expected {expected}, got {actual}", message);
        public static void AreNotEqual<T>(T expected, T actual, string? message = null) =>
            Check(!EqualityComparer<T>.Default.Equals(expected, actual), $"Expected other than {expected}", message);

        private static bool IsNothing(object? value) => value is null || (value is Object target && target == null);
    }
}
