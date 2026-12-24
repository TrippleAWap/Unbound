namespace Unity.Jobs
{
    /// <summary>Jobs are done by the time they are scheduled.</summary>
    public struct JobHandle
    {
        public readonly bool IsCompleted => true;
        public readonly void Complete() { }
        public static void ScheduleBatchedJobs() { }
        public static JobHandle CombineDependencies(JobHandle a, JobHandle b) => default;
        public static JobHandle CombineDependencies(JobHandle a, JobHandle b, JobHandle c) => default;
        public static JobHandle CombineDependencies(Collections.NativeArray<JobHandle> jobs) => default;
    }

    [AttributeUsage(AttributeTargets.Assembly, AllowMultiple = true)]
    public sealed class RegisterGenericJobTypeAttribute(Type type) : Attribute
    {
        public Type ConcreteType { get; } = type;
    }

    public interface IJob
    {
        void Execute();
    }

    public interface IJobParallelFor
    {
        void Execute(int index);
    }

    public static class IJobExtensions
    {
        public static JobHandle Schedule<T>(this T job, JobHandle after = default) where T : struct, IJob
        {
            job.Execute();
            return default;
        }
        public static void Run<T>(this T job) where T : struct, IJob => job.Execute();
    }

    public static class IJobParallelForExtensions
    {
        private static readonly ParallelOptions LeavingTwoThreads =
            new() { MaxDegreeOfParallelism = Math.Max(1, Environment.ProcessorCount - 2) };

        public static JobHandle Schedule<T>(this T job, int length, int batch, JobHandle after = default) where T : struct, IJobParallelFor
        {
            var step = Math.Max(batch, 1);
            Parallel.For(0, (length + step - 1) / step, LeavingTwoThreads, part =>
            {
                var own = job;
                var end = Math.Min(length, (part + 1) * step);
                for (var i = part * step; i < end; i++)
                    own.Execute(i);
            });
            return default;
        }

        public static void Run<T>(this T job, int length) where T : struct, IJobParallelFor
        {
            for (var i = 0; i < length; i++)
                job.Execute(i);
        }
    }
}

namespace Unity.Burst
{
    public enum FloatMode { Default, Strict, Deterministic, Fast }
    public enum FloatPrecision { Standard, High, Medium, Low }

    [AttributeUsage(AttributeTargets.All)]
    public sealed class BurstCompileAttribute(FloatPrecision precision, FloatMode mode) : Attribute
    {
        public BurstCompileAttribute() : this(default, default) { }
        public bool CompileSynchronously { get; set; }
        public bool DisableSafetyChecks { get; set; }
        public FloatPrecision FloatPrecision { get; set; } = precision;
        public FloatMode FloatMode { get; set; } = mode;
    }
}

namespace UnityEngine.Profiling
{
    /// <summary>Nobody looks at the measurements.</summary>
    public static class Profiler
    {
        public static bool enabled { get; set; }
        public static void BeginSample(string name) { }
        public static void BeginSample(string name, Object? target) { }
        public static void EndSample() { }
    }

    public sealed class CustomSampler
    {
        private CustomSampler(string name) => this.name = name;
        public string name { get; }
        public static CustomSampler Create(string name) => new(name);
        public void Begin() { }
        public void Begin(Object? target) { }
        public void End() { }
    }
}

namespace Unity.Profiling
{
    public readonly struct ProfilerMarker(string name)
    {
        public string Name { get; } = name;
        public void Begin() { }
        public void End() { }
        public AutoScope Auto() => default;

        public readonly struct AutoScope : IDisposable
        {
            public void Dispose() { }
        }
    }
}
