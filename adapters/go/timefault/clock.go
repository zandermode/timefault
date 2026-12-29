// Package timefault provides the TimeFault Go adapter: a deterministic
// virtual clock with independent wall and monotonic domains, plus virtual
// timers bound to the monotonic domain.
//
// Go's standard library reads the OS clock directly and cannot be patched
// safely, so this adapter uses dependency injection: application code takes a
// *Clock (or a small interface) instead of calling time.Now directly.
//
// Wall-clock rollback actions (RewindWall, SetWall, negative JumpWall) never
// move the monotonic clock backwards. The host clock is never modified.
package timefault

import (
	"container/heap"
	"errors"
	"fmt"
	"math"
	"os"
	"strconv"
	"sync"
	"time"
)

const (
	// NS32Min and NS32Max are the signed 32-bit Unix timestamp bounds.
	NS32Min = math.MinInt32
	NS32Max = math.MaxInt32
)

// Event is one audit entry describing a clock mutation.
type Event struct {
	Seq             int
	Kind            string
	WallBefore      time.Time
	WallAfter       time.Time
	MonotonicBefore time.Duration
	MonotonicAfter  time.Duration
}

// TimerID identifies a virtual timer.
type TimerID int64

type timer struct {
	id      TimerID
	dueMono time.Duration
	period  time.Duration // 0 for one-shot
	fn      func()
	index   int
}

type timerHeap []*timer

func (h timerHeap) Len() int { return len(h) }
func (h timerHeap) Less(i, j int) bool {
	if h[i].dueMono != h[j].dueMono {
		return h[i].dueMono < h[j].dueMono
	}
	return h[i].id < h[j].id
}
func (h timerHeap) Swap(i, j int) {
	h[i], h[j] = h[j], h[i]
	h[i].index = i
	h[j].index = j
}
func (h *timerHeap) Push(x any) {
	t := x.(*timer)
	t.index = len(*h)
	*h = append(*h, t)
}
func (h *timerHeap) Pop() any {
	old := *h
	n := len(old)
	t := old[n-1]
	old[n-1] = nil
	*h = old[:n-1]
	return t
}

// Clock is a deterministic virtual clock with independent wall and monotonic
// domains. All methods are safe for concurrent use.
type Clock struct {
	mu          sync.Mutex
	wallNs      int64
	monoNs      int64
	rate        float64
	driftPpm    int
	frozen      bool
	zone        *time.Location
	seq         int
	history     []Event
	timers      timerHeap
	nextTimerID TimerID
}

// New creates a virtual clock starting at start with monotonic time 0 in UTC.
func New(start time.Time) *Clock {
	return &Clock{
		wallNs: start.UnixNano(),
		monoNs: 0,
		rate:   1.0,
		zone:   time.UTC,
	}
}

// FromRFC3339 creates a clock from an RFC 3339 instant.
func FromRFC3339(value string) (*Clock, error) {
	t, err := time.Parse(time.RFC3339Nano, value)
	if err != nil {
		return nil, fmt.Errorf("invalid RFC 3339 instant %q: %w", value, err)
	}
	return New(t), nil
}

// FromEnvironment builds a clock from TIMEFAULT_* variables (nil, nil when
// TIMEFAULT_WALL_TIME is absent).
func FromEnvironment(env map[string]string) (*Clock, error) {
	wall := env["TIMEFAULT_WALL_TIME"]
	if wall == "" {
		return nil, nil
	}
	c, err := FromRFC3339(wall)
	if err != nil {
		return nil, err
	}
	if raw := env["TIMEFAULT_MONOTONIC_NS"]; raw != "" {
		mono, err := strconv.ParseInt(raw, 10, 64)
		if err != nil || mono < 0 {
			return nil, fmt.Errorf("invalid TIMEFAULT_MONOTONIC_NS %q", raw)
		}
		c.monoNs = mono
	}
	if tz := env["TIMEFAULT_TIMEZONE"]; tz != "" {
		loc, err := time.LoadLocation(tz)
		if err != nil {
			return nil, fmt.Errorf("invalid TIMEFAULT_TIMEZONE %q: %w", tz, err)
		}
		c.zone = loc
	}
	return c, nil
}

// FromProcessEnvironment reads TIMEFAULT_* from the process environment.
func FromProcessEnvironment() (*Clock, error) {
	return FromEnvironment(map[string]string{
		"TIMEFAULT_WALL_TIME":    os.Getenv("TIMEFAULT_WALL_TIME"),
		"TIMEFAULT_MONOTONIC_NS": os.Getenv("TIMEFAULT_MONOTONIC_NS"),
		"TIMEFAULT_TIMEZONE":     os.Getenv("TIMEFAULT_TIMEZONE"),
	})
}

// ---- readers ---------------------------------------------------------------

// Now returns the current virtual wall time in UTC.
func (c *Clock) Now() time.Time {
	c.mu.Lock()
	defer c.mu.Unlock()
	return time.Unix(0, c.wallNs).UTC()
}

// NowIn returns the current virtual wall time in loc (or the clock's
// configured timezone when loc is nil).
func (c *Clock) NowIn(loc *time.Location) time.Time {
	c.mu.Lock()
	defer c.mu.Unlock()
	if loc == nil {
		loc = c.zone
	}
	return time.Unix(0, c.wallNs).In(loc)
}

// Time returns the current wall time as fractional Unix seconds.
func (c *Clock) Time() float64 {
	c.mu.Lock()
	defer c.mu.Unlock()
	return float64(c.wallNs) / 1e9
}

// Monotonic returns the virtual monotonic clock (never decreases).
func (c *Clock) Monotonic() time.Duration {
	c.mu.Lock()
	defer c.mu.Unlock()
	return time.Duration(c.monoNs)
}

// Frozen reports whether tick progression is frozen.
func (c *Clock) Frozen() bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.frozen
}

// Rate returns the tick rate multiplier.
func (c *Clock) Rate() float64 {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.rate
}

// DriftPpm returns the persistent drift in parts per million.
func (c *Clock) DriftPpm() int {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.driftPpm
}

// PendingTimers returns the number of scheduled virtual timers.
func (c *Clock) PendingTimers() int {
	c.mu.Lock()
	defer c.mu.Unlock()
	return len(c.timers)
}

// History returns a copy of the audit log.
func (c *Clock) History() []Event {
	c.mu.Lock()
	defer c.mu.Unlock()
	out := make([]Event, len(c.history))
	copy(out, c.history)
	return out
}

// UnixTimestamp returns the wall clock as whole Unix seconds.
func (c *Clock) UnixTimestamp() int64 {
	c.mu.Lock()
	defer c.mu.Unlock()
	return floorDiv(c.wallNs, 1e9)
}

// FitsInt32 reports whether the Unix timestamp fits in a signed 32-bit int.
func (c *Clock) FitsInt32() bool {
	ts := c.UnixTimestamp()
	return ts >= NS32Min && ts <= NS32Max
}

// OverflowsInt32 reports whether the Unix timestamp overflows a signed 32-bit int.
func (c *Clock) OverflowsInt32() bool {
	return !c.FitsInt32()
}

func floorDiv(a, b int64) int64 {
	q := a / b
	if (a%b != 0) && ((a < 0) != (b < 0)) {
		q--
	}
	return q
}

// ---- mutations -------------------------------------------------------------

func (c *Clock) record(kind string, wallBefore, monoBefore int64) {
	c.seq++
	c.history = append(c.history, Event{
		Seq:             c.seq,
		Kind:            kind,
		WallBefore:      time.Unix(0, wallBefore).UTC(),
		WallAfter:       time.Unix(0, c.wallNs).UTC(),
		MonotonicBefore: time.Duration(monoBefore),
		MonotonicAfter:  time.Duration(c.monoNs),
	})
}

// Advance moves real time: wall and monotonic move together. Timers fire at
// their exact due instants (callbacks observe the clock at the due time).
func (c *Clock) Advance(d time.Duration) error {
	if d < 0 {
		return errors.New("advance duration must not be negative; use RewindWall")
	}
	c.mu.Lock()
	wb, mb := c.wallNs, c.monoNs
	target := c.monoNs + int64(d)
	c.mu.Unlock()
	c.stepTo(target, true)
	c.mu.Lock()
	c.record("advance", wb, mb)
	c.mu.Unlock()
	return nil
}

// RewindWall moves wall time backwards. Monotonic time and timers are untouched.
func (c *Clock) RewindWall(d time.Duration) error {
	if d < 0 {
		return errors.New("rewind duration must not be negative")
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	wb, mb := c.wallNs, c.monoNs
	c.wallNs -= int64(d)
	c.record("rewind", wb, mb)
	return nil
}

// SetWall sets wall time to an absolute instant. Monotonic time is untouched.
func (c *Clock) SetWall(t time.Time) error {
	c.mu.Lock()
	defer c.mu.Unlock()
	wb, mb := c.wallNs, c.monoNs
	c.wallNs = t.UnixNano()
	c.record("set", wb, mb)
	return nil
}

// JumpWall applies an instantaneous signed wall jump. Monotonic time is untouched.
func (c *Clock) JumpWall(d time.Duration) error {
	c.mu.Lock()
	defer c.mu.Unlock()
	wb, mb := c.wallNs, c.monoNs
	c.wallNs += int64(d)
	c.record("jump", wb, mb)
	return nil
}

// AdvanceMonotonic advances only the monotonic clock (wall untouched) and
// fires due timers.
func (c *Clock) AdvanceMonotonic(d time.Duration) error {
	if d < 0 {
		return errors.New("monotonic advance must not be negative")
	}
	c.mu.Lock()
	wb, mb := c.wallNs, c.monoNs
	target := c.monoNs + int64(d)
	c.mu.Unlock()
	c.stepTo(target, false)
	c.mu.Lock()
	c.record("advance_monotonic", wb, mb)
	c.mu.Unlock()
	return nil
}

// Freeze blocks tick progression (explicit actions still work).
func (c *Clock) Freeze() {
	c.mu.Lock()
	defer c.mu.Unlock()
	wb, mb := c.wallNs, c.monoNs
	c.frozen = true
	c.record("freeze", wb, mb)
}

// Unfreeze resumes tick progression.
func (c *Clock) Unfreeze() {
	c.mu.Lock()
	defer c.mu.Unlock()
	wb, mb := c.wallNs, c.monoNs
	c.frozen = false
	c.record("unfreeze", wb, mb)
}

// SetRate sets the tick rate multiplier (>= 0).
func (c *Clock) SetRate(rate float64) error {
	if math.IsNaN(rate) || math.IsInf(rate, 0) || rate < 0 {
		return errors.New("rate must be a finite number >= 0")
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	wb, mb := c.wallNs, c.monoNs
	c.rate = rate
	c.record("rate", wb, mb)
	return nil
}

// SetDriftPpm sets persistent drift in ppm (within -999999..=1000000).
func (c *Clock) SetDriftPpm(ppm int) error {
	if ppm < -999_999 || ppm > 1_000_000 {
		return errors.New("drift_ppm must be within -999999..=1000000")
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	wb, mb := c.wallNs, c.monoNs
	c.driftPpm = ppm
	c.record("drift", wb, mb)
	return nil
}

// Tick lets real time elapse, scaled by rate + drift/1e6; skipped when frozen.
func (c *Clock) Tick(real time.Duration) error {
	if real < 0 {
		return errors.New("real duration must not be negative")
	}
	c.mu.Lock()
	if c.frozen {
		c.mu.Unlock()
		return nil
	}
	wb, mb := c.wallNs, c.monoNs
	effective := math.Max(c.rate+float64(c.driftPpm)/1_000_000.0, 0)
	delta := int64(math.Round(float64(real.Nanoseconds()) * effective))
	target := c.monoNs + delta
	c.mu.Unlock()
	c.stepTo(target, true)
	c.mu.Lock()
	c.record("tick", wb, mb)
	c.mu.Unlock()
	return nil
}

// Sleep is a virtual sleep: it advances the clock (honouring freeze, rate and
// drift) instead of blocking the goroutine.
func (c *Clock) Sleep(d time.Duration) error {
	return c.Tick(d)
}

// ---- virtual timers (monotonic domain) -------------------------------------

// ScheduleAfter runs fn once after delay of monotonic virtual time.
func (c *Clock) ScheduleAfter(delay time.Duration, fn func()) TimerID {
	c.mu.Lock()
	defer c.mu.Unlock()
	if delay < 0 {
		delay = 0
	}
	c.nextTimerID++
	t := &timer{id: c.nextTimerID, dueMono: time.Duration(c.monoNs) + delay, fn: fn}
	heap.Push(&c.timers, t)
	return t.id
}

// ScheduleEvery runs fn every period of monotonic virtual time until cancelled.
func (c *Clock) ScheduleEvery(period time.Duration, fn func()) TimerID {
	if period <= 0 {
		period = time.Nanosecond
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	c.nextTimerID++
	t := &timer{id: c.nextTimerID, dueMono: time.Duration(c.monoNs) + period, period: period, fn: fn}
	heap.Push(&c.timers, t)
	return t.id
}

// CancelTimer removes a pending timer. Returns false if it was not found.
func (c *Clock) CancelTimer(id TimerID) bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	for i, t := range c.timers {
		if t.id == id {
			heap.Remove(&c.timers, i)
			return true
		}
	}
	return false
}

// stepTo moves the monotonic clock to targetMonoNs (and wall time by the same
// delta when moveWall is true), firing timers in (due, id) order at their
// exact due instants. The clock lock is released while a callback runs, so
// callbacks may call clock methods (for example Monotonic or ScheduleAfter).
func (c *Clock) stepTo(targetMonoNs int64, moveWall bool) {
	guard := 0
	for {
		c.mu.Lock()
		if len(c.timers) > 0 && int64(c.timers[0].dueMono) <= targetMonoNs {
			guard++
			if guard > 1_000_000 {
				c.mu.Unlock()
				panic("timefault: timer loop exceeded 1,000,000 iterations")
			}
			next := heap.Pop(&c.timers).(*timer)
			if int64(next.dueMono) > c.monoNs {
				step := int64(next.dueMono) - c.monoNs
				c.monoNs = int64(next.dueMono)
				if moveWall {
					c.wallNs += step
				}
			}
			if next.period > 0 {
				heap.Push(&c.timers, &timer{
					id:      next.id,
					dueMono: next.dueMono + next.period,
					period:  next.period,
					fn:      next.fn,
				})
			}
			fn := next.fn
			c.mu.Unlock()
			if fn != nil {
				fn()
			}
			continue
		}
		if targetMonoNs > c.monoNs {
			step := targetMonoNs - c.monoNs
			c.monoNs = targetMonoNs
			if moveWall {
				c.wallNs += step
			}
		}
		c.mu.Unlock()
		return
	}
}
