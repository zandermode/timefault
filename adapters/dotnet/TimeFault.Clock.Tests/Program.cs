using System.Globalization;
using TimeFault;

// Dependency-free test runner for the .NET adapter.
var passed = 0;
var failed = new List<string>();

void Test(string name, Action body)
{
    try
    {
        body();
        passed++;
        Console.WriteLine($"ok   - {name}");
    }
    catch (Exception ex)
    {
        failed.Add($"{name}: {ex.Message}");
        Console.WriteLine($"FAIL - {name}: {ex.Message}");
    }
}

void Eq<T>(T expected, T actual, string what)
{
    if (!EqualityComparer<T>.Default.Equals(expected, actual))
        throw new Exception($"{what}: expected {expected} but got {actual}");
}

string Rfc(DateTimeOffset t) => t.ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ss.fffffffZ", CultureInfo.InvariantCulture);

Test("advance moves wall and monotonic together", () =>
{
    var c = VirtualTimeProvider.FromRfc3339("2027-01-01T00:00:00Z");
    c.Advance(TimeSpan.FromMinutes(5));
    Eq("2027-01-01T00:05:00.0000000Z", Rfc(c.GetUtcNow()), "wall");
    Eq(TimeSpan.FromMinutes(5), c.Monotonic, "monotonic");
});

Test("wall rollback never moves monotonic backwards", () =>
{
    var c = VirtualTimeProvider.FromRfc3339("2027-01-01T01:00:00Z");
    c.Advance(TimeSpan.FromSeconds(60));
    var mono = c.MonotonicNanos;
    c.RewindWall(TimeSpan.FromHours(2));
    Eq("2026-12-31T23:01:00.0000000Z", Rfc(c.GetUtcNow()), "wall after rewind");
    Eq(mono, c.MonotonicNanos, "monotonic after rewind");
    c.JumpWall(TimeSpan.FromHours(-1));
    c.SetWall(DateTimeOffset.Parse("2027-01-01T00:00:00Z", CultureInfo.InvariantCulture));
    Eq(mono, c.MonotonicNanos, "monotonic after jump/set");
});

Test("TimeProvider timestamp frequency and monotonic ticks", () =>
{
    var c = VirtualTimeProvider.FromRfc3339("2027-01-01T00:00:00Z");
    Eq(TimeSpan.TicksPerSecond, c.TimestampFrequency, "frequency");
    var t0 = c.GetTimestamp();
    c.Advance(TimeSpan.FromSeconds(2));
    Eq(t0 + 2 * TimeSpan.TicksPerSecond, c.GetTimestamp(), "timestamp delta");
});

Test("timers fire at exact due instants in order", () =>
{
    var c = VirtualTimeProvider.FromRfc3339("2027-01-01T00:00:00Z");
    var log = new List<string>();
    c.CreateTimer(_ => log.Add($"t5@{c.Monotonic.TotalSeconds}"), null, TimeSpan.FromSeconds(5), Timeout.InfiniteTimeSpan);
    c.CreateTimer(_ => log.Add($"t1@{c.Monotonic.TotalSeconds}"), null, TimeSpan.FromSeconds(1), Timeout.InfiniteTimeSpan);
    c.CreateTimer(_ => log.Add($"t1b@{c.Monotonic.TotalSeconds}"), null, TimeSpan.FromSeconds(1), Timeout.InfiniteTimeSpan);
    c.Advance(TimeSpan.FromSeconds(10));
    Eq("t1@1,t1b@1,t5@5", string.Join(",", log), "timer log");
    Eq(TimeSpan.FromSeconds(10), c.Monotonic, "final monotonic");
});

Test("periodic timer repeats, can be changed and disposed", () =>
{
    var c = VirtualTimeProvider.FromRfc3339("2027-01-01T00:00:00Z");
    var ticks = new List<double>();
    ITimer? timer = null;
    timer = c.CreateTimer(_ =>
    {
        ticks.Add(c.Monotonic.TotalSeconds);
        if (ticks.Count == 3) timer!.Change(Timeout.InfiniteTimeSpan, Timeout.InfiniteTimeSpan);
    }, null, TimeSpan.FromSeconds(1), TimeSpan.FromSeconds(1));
    c.Advance(TimeSpan.FromSeconds(10));
    Eq("1,2,3", string.Join(",", ticks), "ticks");
    Eq(0, c.PendingTimers, "pending");
    timer.Dispose();
});

Test("freeze blocks tick; rate and drift scale tick", () =>
{
    var c = VirtualTimeProvider.FromRfc3339("2027-01-01T00:00:00Z");
    c.Freeze();
    c.Tick(TimeSpan.FromSeconds(10));
    Eq(TimeSpan.Zero, c.Monotonic, "frozen tick ignored");
    c.Unfreeze();
    c.SetRate(2.0);
    c.Tick(TimeSpan.FromSeconds(10));
    Eq(TimeSpan.FromSeconds(20), c.Monotonic, "2x rate");
    c.SetRate(1.0);
    c.SetDriftPpm(-100_000);
    c.Tick(TimeSpan.FromSeconds(10));
    Eq(TimeSpan.FromSeconds(29), c.Monotonic, "90% effective");
});

Test("timezone conversion and DST gap", () =>
{
    var ny = TimeZoneInfo.FindSystemTimeZoneById("America/New_York");
    var c = VirtualTimeProvider.FromRfc3339("2027-03-14T06:30:00Z");
    Eq("2027-03-14T01:30:00-05:00", c.NowIn(ny).ToString("yyyy-MM-ddTHH:mm:sszzz", CultureInfo.InvariantCulture), "local before DST");
    c.Advance(TimeSpan.FromMinutes(30));
    Eq("2027-03-14T03:00:00-04:00", c.NowIn(ny).ToString("yyyy-MM-ddTHH:mm:sszzz", CultureInfo.InvariantCulture), "local after DST");
});

Test("2038 helpers and negative timestamps", () =>
{
    var c = VirtualTimeProvider.FromRfc3339("2038-01-19T03:14:07Z");
    Eq(true, c.FitsInt32, "fits");
    c.Advance(TimeSpan.FromSeconds(1));
    Eq(2147483648L, c.UnixTimestamp, "ts");
    Eq(true, c.OverflowsInt32, "overflows");
    var pre = VirtualTimeProvider.FromRfc3339("1969-12-31T23:59:59Z");
    Eq(-1L, pre.UnixTimestamp, "negative ts");
});

Test("environment protocol builds a provider", () =>
{
    var env = new Dictionary<string, string?>
    {
        ["TIMEFAULT_WALL_TIME"] = "2027-01-01T00:30:00+00:00",
        ["TIMEFAULT_MONOTONIC_NS"] = "3600000000000",
        ["TIMEFAULT_TIMEZONE"] = "Europe/Berlin",
    };
    var c = VirtualTimeProvider.FromEnvironment(env)!;
    Eq("2027-01-01T01:30:00+01:00", c.NowIn().ToString("yyyy-MM-ddTHH:mm:sszzz", CultureInfo.InvariantCulture), "local");
    Eq(TimeSpan.FromHours(1), c.Monotonic, "monotonic");
    Eq(null, VirtualTimeProvider.FromEnvironment(new Dictionary<string, string?>()), "absent env");
});

Test("Task.Delay with TimeProvider runs on virtual time", () =>
{
    var c = VirtualTimeProvider.FromRfc3339("2027-01-01T00:00:00Z");
    var task = Task.Delay(TimeSpan.FromSeconds(30), c);
    Eq(false, task.IsCompleted, "not completed yet");
    c.Advance(TimeSpan.FromSeconds(29));
    Eq(false, task.IsCompleted, "still not completed at 29s");
    c.Advance(TimeSpan.FromSeconds(1));
    Eq(true, task.IsCompleted, "completed at 30s");
});

Test("PeriodicTimer with TimeProvider ticks on virtual time", () =>
{
    var c = VirtualTimeProvider.FromRfc3339("2027-01-01T00:00:00Z");
    using var timer = new PeriodicTimer(TimeSpan.FromSeconds(10), c);
    var first = timer.WaitForNextTickAsync().AsTask();
    Eq(false, first.IsCompleted, "not completed at 0s");
    c.Advance(TimeSpan.FromSeconds(9));
    Eq(false, first.IsCompleted, "not completed at 9s");
    c.Advance(TimeSpan.FromSeconds(1));
    Eq(true, first.IsCompleted, "completed at 10s");
    Eq(true, first.GetAwaiter().GetResult(), "tick result");
    var second = timer.WaitForNextTickAsync().AsTask();
    c.Advance(TimeSpan.FromSeconds(10));
    Eq(true, second.IsCompleted, "second tick at 20s");
});

Test("Task.WaitAsync timeout with TimeProvider uses virtual time", () =>
{
    var c = VirtualTimeProvider.FromRfc3339("2027-01-01T00:00:00Z");
    var never = new TaskCompletionSource<int>().Task;
    var wait = never.WaitAsync(TimeSpan.FromSeconds(5), c);
    c.Advance(TimeSpan.FromSeconds(4));
    Eq(false, wait.IsCompleted, "not timed out at 4s");
    c.Advance(TimeSpan.FromSeconds(1));
    Eq(true, wait.IsCompleted, "timed out at 5s");
    Eq(true, wait.IsFaulted || wait.IsCanceled, "timeout faults/cancels");
});

Test("audit history records mutations", () =>
{
    var c = VirtualTimeProvider.FromRfc3339("2027-01-01T00:00:00Z");
    c.Advance(TimeSpan.FromSeconds(1));
    c.RewindWall(TimeSpan.FromMilliseconds(500));
    Eq(2, c.History.Count, "history count");
    Eq("advance", c.History[0].Kind, "first");
    Eq("rewind", c.History[1].Kind, "second");
});

Console.WriteLine();
Console.WriteLine($"{passed} passed, {failed.Count} failed");
return failed.Count == 0 ? 0 : 1;
