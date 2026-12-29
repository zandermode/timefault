package timefault

import (
	"sync"
	"time"
)

// This file mirrors the most common time-package helpers on the virtual clock:
// Since, Until, After, NewTimer, AfterFunc, NewTicker. Go's standard library
// cannot be patched globally, so application code that needs virtual time
// should take a *Clock and use these methods instead of the time package
// equivalents.

// Since returns the virtual wall duration elapsed since t.
func (c *Clock) Since(t time.Time) time.Duration {
	return c.Now().Sub(t)
}

// Until returns the virtual wall duration until t (negative if t is in the past).
func (c *Clock) Until(t time.Time) time.Duration {
	return t.Sub(c.Now())
}

// Timer mirrors time.Timer and is driven by the virtual clock. C receives the
// virtual wall time at the moment the timer fires.
type Timer struct {
	C <-chan time.Time

	ch      chan time.Time
	clock   *Clock
	mu      sync.Mutex
	id      TimerID
	stopped bool
}

// After waits for the virtual clock to advance by d and then sends the current
// virtual wall time on the returned channel (mirrors time.After).
func (c *Clock) After(d time.Duration) <-chan time.Time {
	return c.NewTimer(d).C
}

// NewTimer creates a Timer that fires once after d of virtual monotonic time.
func (c *Clock) NewTimer(d time.Duration) *Timer {
	ch := make(chan time.Time, 1)
	t := &Timer{C: ch, ch: ch, clock: c}
	t.mu.Lock()
	t.id = c.ScheduleAfter(d, func() {
		t.mu.Lock()
		t.stopped = true
		t.mu.Unlock()
		select {
		case ch <- c.Now():
		default:
		}
	})
	t.mu.Unlock()
	return t
}

// AfterFunc runs fn once after d of virtual monotonic time (mirrors
// time.AfterFunc). The returned Timer has a nil channel.
func (c *Clock) AfterFunc(d time.Duration, fn func()) *Timer {
	t := &Timer{clock: c}
	t.mu.Lock()
	t.id = c.ScheduleAfter(d, func() {
		t.mu.Lock()
		t.stopped = true
		t.mu.Unlock()
		if fn != nil {
			fn()
		}
	})
	t.mu.Unlock()
	return t
}

// Stop prevents the timer from firing. It reports whether it stopped the
// timer (false if the timer had already fired or been stopped).
func (t *Timer) Stop() bool {
	t.mu.Lock()
	if t.stopped {
		t.mu.Unlock()
		return false
	}
	t.stopped = true
	id := t.id
	t.mu.Unlock()
	return t.clock.CancelTimer(id)
}

// Reset changes the timer to fire after d of virtual monotonic time. It
// reports whether the timer was active before the reset.
func (t *Timer) Reset(d time.Duration) bool {
	wasActive := t.Stop()
	t.mu.Lock()
	t.stopped = false
	t.id = t.clock.ScheduleAfter(d, func() {
		t.mu.Lock()
		t.stopped = true
		t.mu.Unlock()
		if t.ch != nil {
			select {
			case t.ch <- t.clock.Now():
			default:
			}
		}
	})
	t.mu.Unlock()
	return wasActive
}

// Ticker mirrors time.Ticker and is driven by the virtual clock.
type Ticker struct {
	C <-chan time.Time

	ch      chan time.Time
	clock   *Clock
	mu      sync.Mutex
	id      TimerID
	stopped bool
}

// NewTicker creates a Ticker that sends the virtual wall time every d of
// virtual monotonic time. It panics if d <= 0 (like time.NewTicker).
func (c *Clock) NewTicker(d time.Duration) *Ticker {
	if d <= 0 {
		panic("timefault: non-positive interval for NewTicker")
	}
	ch := make(chan time.Time, 1)
	t := &Ticker{C: ch, ch: ch, clock: c}
	t.mu.Lock()
	t.id = c.ScheduleEvery(d, func() {
		select {
		case ch <- c.Now():
		default:
		}
	})
	t.mu.Unlock()
	return t
}

// Stop turns off the ticker. No more ticks are sent after Stop returns.
func (t *Ticker) Stop() {
	t.mu.Lock()
	if t.stopped {
		t.mu.Unlock()
		return
	}
	t.stopped = true
	id := t.id
	t.mu.Unlock()
	t.clock.CancelTimer(id)
}

// Reset stops the ticker and resets its period to d. It panics if d <= 0.
func (t *Ticker) Reset(d time.Duration) {
	if d <= 0 {
		panic("timefault: non-positive interval for Ticker.Reset")
	}
	t.Stop()
	t.mu.Lock()
	t.stopped = false
	t.id = t.clock.ScheduleEvery(d, func() {
		select {
		case t.ch <- t.clock.Now():
		default:
		}
	})
	t.mu.Unlock()
}
