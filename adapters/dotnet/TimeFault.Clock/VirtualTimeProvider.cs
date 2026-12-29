using System.Globalization;

namespace TimeFault;

/// <summary>One audit entry describing a clock mutation.</summary>
public sealed record ClockEvent(
    long Seq,
    string Kind,
    DateTimeOffset WallBefore,
    DateTimeOffset WallAfter,
    long MonotonicBeforeNs,
    long MonotonicAfterNs);

/// <summary>
/// Deterministic virtual <see cref="TimeProvider"/> with independent wall and
/// monotonic domains and virtual timers bound to the monotonic domain.
///
/// Wall-clock rollback actions (<see cref="RewindWall"/>, <see cref="SetWall"/>,
/// negative <see cref="JumpWall"/>) never move the monotonic clock backwards.
/// Timers created with <see cref="CreateTimer"/> fire at their exact due
/// instants during <see cref="Advance"/>, <see cref="AdvanceMonotonic"/> and
/// <see cref="Tick"/>. The host clock is never modified.
///
/// .NET 8 APIs that take a <see cref="TimeProvider"/> (for example
/// <c>Task.Delay(TimeSpan, TimeProvider)</c> and <c>PeriodicTimer(TimeSpan, TimeProvider)</c>)
/// work with this provider directly.
/// </summary>
public sealed class VirtualTimeProvider : TimeProvider
{
    public const long NanosPerTick = 100; // TimestampFrequency = 10 MHz (TimeSpan ticks)
    private const long NanosPerSecond = 1_000_000_000L;

    private readonly object _gate = new();
    private readonly List<ClockEvent> _history = new();
    private readonly List<VirtualTimer> _timers = new();
    private long _wallNs;
    private long _monoNs;
    private double _rate = 1.0;
    private int _driftPpm;
    private bool _frozen;
    private long _seq;
    private long _nextTimerId = 1;
    private TimeZoneInfo _localZone;

    public VirtualTimeProvider(DateTimeOffset start, long monotonicStartNs = 0, TimeZoneInfo? localZone = null)
    {
        if (monotonicStartNs < 0) throw new ArgumentOutOfRangeException(nameof(monotonicStartNs), "must be >= 0");
        _wallNs = ToNs(start);
        _monoNs = monotonicStartNs;
        _localZone = localZone ?? TimeZoneInfo.Utc;
    }

    public static VirtualTimeProvider FromRfc3339(string value) =>
        new(DateTimeOffset.Parse(value, CultureInfo.InvariantCulture, DateTimeStyles.RoundtripKind));

    /// <summary>Build a provider from TIMEFAULT_* environment variables, or null when absent.</summary>
    public static VirtualTimeProvider? FromEnvironment(IReadOnlyDictionary<string, string?> env)
    {
        if (!env.TryGetValue("TIMEFAULT_WALL_TIME", out var wall) || string.IsNullOrEmpty(wall)) return null;
        var start = DateTimeOffset.Parse(wall, CultureInfo.InvariantCulture, DateTimeStyles.RoundtripKind);
        long mono = 0;
        if (env.TryGetValue("TIMEFAULT_MONOTONIC_NS", out var rawMono) && !string.IsNullOrEmpty(rawMono))
        {
            mono = long.Parse(rawMono, CultureInfo.InvariantCulture);
        }
        TimeZoneInfo zone = TimeZoneInfo.Utc;
        if (env.TryGetValue("TIMEFAULT_TIMEZONE", out var tz) && !string.IsNullOrEmpty(tz))
        {
            zone = TimeZoneInfo.FindSystemTimeZoneById(tz);
        }
        return new VirtualTimeProvider(start, mono, zone);
    }

    public static VirtualTimeProvider? FromEnvironment()
    {
        var env = new Dictionary<string, string?>
        {
            ["TIMEFAULT_WALL_TIME"] = Environment.GetEnvironmentVariable("TIMEFAULT_WALL_TIME"),
            ["TIMEFAULT_MONOTONIC_NS"] = Environment.GetEnvironmentVariable("TIMEFAULT_MONOTONIC_NS"),
            ["TIMEFAULT_TIMEZONE"] = Environment.GetEnvironmentVariable("TIMEFAULT_TIMEZONE"),
        };
        return FromEnvironment(env);
    }

    // ---- TimeProvider -------------------------------------------------------

    public override long TimestampFrequency => TimeSpan.TicksPerSecond;

    public override DateTimeOffset GetUtcNow()
    {
        lock (_gate) return WallFromNs(_wallNs);
    }

    public override long GetTimestamp()
    {
        lock (_gate) return _monoNs / NanosPerTick;
    }

    public override TimeZoneInfo LocalTimeZone => _localZone;

    public override ITimer CreateTimer(TimerCallback callback, object? state, TimeSpan dueTime, TimeSpan period)
    {
        ArgumentNullException.ThrowIfNull(callback);
        var timer = new VirtualTimer(this, callback, state);
        timer.Change(dueTime, period);
        return timer;
    }

    // ---- readers ------------------------------------------------------------

    public long WallUnixNanos { get { lock (_gate) return _wallNs; } }
    public long MonotonicNanos { get { lock (_gate) return _monoNs; } }
    public TimeSpan Monotonic => TimeSpan.FromTicks(MonotonicNanos / NanosPerTick);
    public bool IsFrozen { get { lock (_gate) return _frozen; } }
    public double Rate { get { lock (_gate) return _rate; } }
    public int DriftPpm { get { lock (_gate) return _driftPpm; } }
    public int PendingTimers { get { lock (_gate) return _timers.Count(t => t.Active); } }
    public IReadOnlyList<ClockEvent> History { get { lock (_gate) return _history.ToArray(); } }

    /// <summary>Current wall time in a specific timezone (null = configured local zone).</summary>
    public DateTimeOffset NowIn(TimeZoneInfo? zone = null)
    {
        var now = GetUtcNow();
        return TimeZoneInfo.ConvertTime(now, zone ?? _localZone);
    }

    public long UnixTimestamp { get { lock (_gate) return FloorDiv(_wallNs, NanosPerSecond); } }

    public bool FitsInt32
    {
        get { var ts = UnixTimestamp; return ts >= int.MinValue && ts <= int.MaxValue; }
    }

    public bool OverflowsInt32 => !FitsInt32;

    // ---- mutations ----------------------------------------------------------

    private void Record(string kind, long wallBefore, long monoBefore)
    {
        _seq += 1;
        _history.Add(new ClockEvent(_seq, kind, WallFromNs(wallBefore), WallFromNs(_wallNs), monoBefore, _monoNs));
    }

    /// <summary>Advance real time: wall and monotonic move together; timers fire at due instants.</summary>
    public void Advance(TimeSpan by)
    {
        if (by < TimeSpan.Zero) throw new ArgumentOutOfRangeException(nameof(by), "advance duration must not be negative; use RewindWall");
        long wb, mb, target;
        lock (_gate)
        {
            wb = _wallNs; mb = _monoNs; target = checked(_monoNs + ToNs(by));
        }
        StepTo(target, moveWall: true);
        lock (_gate) Record("advance", wb, mb);
    }

    /// <summary>Move wall time backwards. Monotonic time and timers are untouched.</summary>
    public void RewindWall(TimeSpan by)
    {
        if (by < TimeSpan.Zero) throw new ArgumentOutOfRangeException(nameof(by), "rewind duration must not be negative");
        lock (_gate)
        {
            long wb = _wallNs, mb = _monoNs;
            _wallNs = checked(_wallNs - ToNs(by));
            Record("rewind", wb, mb);
        }
    }

    /// <summary>Set wall time to an absolute instant. Monotonic time is untouched.</summary>
    public void SetWall(DateTimeOffset instant)
    {
        lock (_gate)
        {
            long wb = _wallNs, mb = _monoNs;
            _wallNs = ToNs(instant);
            Record("set", wb, mb);
        }
    }

    /// <summary>Instantaneous signed wall jump. Monotonic time is untouched.</summary>
    public void JumpWall(TimeSpan by)
    {
        lock (_gate)
        {
            long wb = _wallNs, mb = _monoNs;
            _wallNs = checked(_wallNs + ToNs(by));
            Record("jump", wb, mb);
        }
    }

    /// <summary>Advance only the monotonic clock (wall untouched) and fire due timers.</summary>
    public void AdvanceMonotonic(TimeSpan by)
    {
        if (by < TimeSpan.Zero) throw new ArgumentOutOfRangeException(nameof(by), "monotonic advance must not be negative");
        long wb, mb, target;
        lock (_gate)
        {
            wb = _wallNs; mb = _monoNs; target = checked(_monoNs + ToNs(by));
        }
        StepTo(target, moveWall: false);
        lock (_gate) Record("advance_monotonic", wb, mb);
    }

    public void Freeze()
    {
        lock (_gate)
        {
            long wb = _wallNs, mb = _monoNs;
            _frozen = true;
            Record("freeze", wb, mb);
        }
    }

    public void Unfreeze()
    {
        lock (_gate)
        {
            long wb = _wallNs, mb = _monoNs;
            _frozen = false;
            Record("unfreeze", wb, mb);
        }
    }

    public void SetRate(double rate)
    {
        if (double.IsNaN(rate) || double.IsInfinity(rate) || rate < 0)
            throw new ArgumentOutOfRangeException(nameof(rate), "rate must be a finite number >= 0");
        lock (_gate)
        {
            long wb = _wallNs, mb = _monoNs;
            _rate = rate;
            Record("rate", wb, mb);
        }
    }

    public void SetDriftPpm(int ppm)
    {
        if (ppm < -999_999 || ppm > 1_000_000)
            throw new ArgumentOutOfRangeException(nameof(ppm), "drift_ppm must be within -999999..=1000000");
        lock (_gate)
        {
            long wb = _wallNs, mb = _monoNs;
            _driftPpm = ppm;
            Record("drift", wb, mb);
        }
    }

    /// <summary>Let real time elapse, scaled by rate + drift/1e6; skipped when frozen.</summary>
    public void Tick(TimeSpan real)
    {
        if (real < TimeSpan.Zero) throw new ArgumentOutOfRangeException(nameof(real), "real duration must not be negative");
        long wb, mb, target;
        lock (_gate)
        {
            if (_frozen) return;
            wb = _wallNs; mb = _monoNs;
            double effective = Math.Max(_rate + _driftPpm / 1_000_000.0, 0.0);
            long delta = (long)Math.Round(ToNs(real) * effective);
            target = checked(_monoNs + delta);
        }
        StepTo(target, moveWall: true);
        lock (_gate) Record("tick", wb, mb);
    }

    /// <summary>Virtual sleep: advances the clock (honouring freeze/rate/drift) instead of blocking.</summary>
    public void Sleep(TimeSpan duration)
    {
        if (duration < TimeSpan.Zero) throw new ArgumentOutOfRangeException(nameof(duration), "sleep length must not be negative");
        Tick(duration);
    }

    // ---- timers -------------------------------------------------------------

    private sealed class VirtualTimer : ITimer
    {
        private readonly VirtualTimeProvider _owner;
        private readonly TimerCallback _callback;
        private readonly object? _state;
        internal long Id;
        internal long DueNs;
        internal long PeriodNs;
        internal bool Active;

        internal VirtualTimer(VirtualTimeProvider owner, TimerCallback callback, object? state)
        {
            _owner = owner;
            _callback = callback;
            _state = state;
        }

        public bool Change(TimeSpan dueTime, TimeSpan period)
        {
            lock (_owner._gate)
            {
                _owner.RemoveTimerLocked(this);
                if (dueTime == Timeout.InfiniteTimeSpan)
                {
                    Active = false;
                    return true;
                }
                long due = dueTime < TimeSpan.Zero ? 0 : ToNs(dueTime);
                long per = period == Timeout.InfiniteTimeSpan || period <= TimeSpan.Zero ? 0 : ToNs(period);
                if (Id == 0)
                {
                    Id = _owner._nextTimerId++;
                    _owner._timers.Add(this);
                }
                DueNs = checked(_owner._monoNs + due);
                PeriodNs = per;
                Active = true;
                return true;
            }
        }

        public void Dispose()
        {
            lock (_owner._gate)
            {
                Active = false;
                _owner.RemoveTimerLocked(this);
            }
        }

        public ValueTask DisposeAsync()
        {
            Dispose();
            return ValueTask.CompletedTask;
        }

        internal void Invoke() => _callback(_state);
    }

    private void RemoveTimerLocked(VirtualTimer timer)
    {
        if (timer.Id != 0) _timers.Remove(timer);
    }

    private void StepTo(long targetMonoNs, bool moveWall)
    {
        int guard = 0;
        while (true)
        {
            VirtualTimer? next = null;
            lock (_gate)
            {
                foreach (var t in _timers)
                {
                    if (!t.Active || t.DueNs > targetMonoNs) continue;
                    if (next is null || t.DueNs < next.DueNs || (t.DueNs == next.DueNs && t.Id < next.Id))
                        next = t;
                }
                if (next is null)
                {
                    if (targetMonoNs > _monoNs)
                    {
                        long step = targetMonoNs - _monoNs;
                        _monoNs = targetMonoNs;
                        if (moveWall) _wallNs = checked(_wallNs + step);
                    }
                    return;
                }
                if (++guard > 1_000_000) throw new InvalidOperationException("timer loop exceeded 1,000,000 iterations");
                if (next.DueNs > _monoNs)
                {
                    long step = next.DueNs - _monoNs;
                    _monoNs = next.DueNs;
                    if (moveWall) _wallNs = checked(_wallNs + step);
                }
                if (next.PeriodNs > 0)
                {
                    next.DueNs = checked(next.DueNs + next.PeriodNs);
                }
                else
                {
                    next.Active = false;
                }
            }
            next.Invoke();
        }
    }

    // ---- helpers ------------------------------------------------------------

    private const long UnixEpochTicks = 621_355_968_000_000_000L; // 1970-01-01T00:00:00Z in DateTime ticks

    private static long ToNs(TimeSpan ts) => ts.Ticks * NanosPerTick;

    private static DateTimeOffset WallFromNs(long ns) =>
        new(UnixEpochTicks + FloorDiv(ns, NanosPerTick), TimeSpan.Zero);

    private static long ToNs(DateTimeOffset instant) => (instant.UtcTicks - UnixEpochTicks) * NanosPerTick;

    private static long FloorDiv(long a, long b)
    {
        long q = a / b;
        if ((a % b != 0) && ((a < 0) != (b < 0))) q--;
        return q;
    }
}
