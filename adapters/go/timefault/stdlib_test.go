package timefault

import (
	"testing"
	"time"
)

func TestAfterFiresAtExactVirtualInstant(t *testing.T) {
	c := New(time.Date(2027, 1, 1, 0, 0, 0, 0, time.UTC))
	ch := c.After(5 * time.Second)
	if err := c.Advance(4999 * time.Millisecond); err != nil {
		t.Fatal(err)
	}
	select {
	case got := <-ch:
		t.Fatalf("After fired too early at %v", got)
	default:
	}
	if err := c.Advance(time.Millisecond); err != nil {
		t.Fatal(err)
	}
	select {
	case got := <-ch:
		if got.UTC().Format(time.RFC3339) != "2027-01-01T00:00:05Z" {
			t.Fatalf("unexpected fire time %v", got)
		}
	default:
		t.Fatal("After did not fire at its due instant")
	}
}

func TestNewTimerStopAndReset(t *testing.T) {
	c := New(time.Date(2027, 1, 1, 0, 0, 0, 0, time.UTC))
	tm := c.NewTimer(10 * time.Second)
	if err := c.Advance(4 * time.Second); err != nil {
		t.Fatal(err)
	}
	if !tm.Stop() {
		t.Fatal("Stop should report an active timer")
	}
	if tm.Stop() {
		t.Fatal("second Stop should report false")
	}
	if err := c.Advance(20 * time.Second); err != nil {
		t.Fatal(err)
	}
	select {
	case got := <-tm.C:
		t.Fatalf("stopped timer fired at %v", got)
	default:
	}
	// Reset a fired timer: it fires again after the new delay.
	tm2 := c.NewTimer(time.Second)
	if err := c.Advance(time.Second); err != nil {
		t.Fatal(err)
	}
	<-tm2.C
	if tm2.Reset(3 * time.Second) {
		t.Fatal("Reset on a fired timer should report false")
	}
	if err := c.Advance(2 * time.Second); err != nil {
		t.Fatal(err)
	}
	select {
	case <-tm2.C:
		t.Fatal("reset timer fired too early")
	default:
	}
	if err := c.Advance(time.Second); err != nil {
		t.Fatal(err)
	}
	select {
	case got := <-tm2.C:
		if got.UTC().Format(time.RFC3339) != "2027-01-01T00:00:28Z" {
			t.Fatalf("unexpected reset fire time %v", got)
		}
	default:
		t.Fatal("reset timer did not fire")
	}
}

func TestAfterFuncRunsOnVirtualAdvance(t *testing.T) {
	c := New(time.Date(2027, 1, 1, 0, 0, 0, 0, time.UTC))
	fired := 0
	tm := c.AfterFunc(2*time.Second, func() { fired++ })
	if err := c.Advance(time.Second); err != nil {
		t.Fatal(err)
	}
	if fired != 0 {
		t.Fatalf("AfterFunc fired early: %d", fired)
	}
	if err := c.Advance(time.Second); err != nil {
		t.Fatal(err)
	}
	if fired != 1 {
		t.Fatalf("AfterFunc fired %d times, want 1", fired)
	}
	if tm.Stop() {
		t.Fatal("Stop after firing should report false")
	}
}

func TestNewTickerPeriodicStopAndReset(t *testing.T) {
	c := New(time.Date(2027, 1, 1, 0, 0, 0, 0, time.UTC))
	tk := c.NewTicker(2 * time.Second)
	defer tk.Stop()
	if err := c.Advance(5 * time.Second); err != nil {
		t.Fatal(err)
	}
	// Buffer is 1, so ticks coalesce; the first tick is at +2s.
	select {
	case got := <-tk.C:
		if got.UTC().Format(time.RFC3339) != "2027-01-01T00:00:02Z" {
			t.Fatalf("unexpected first tick %v", got)
		}
	default:
		t.Fatal("ticker did not tick")
	}
	if c.PendingTimers() != 1 {
		t.Fatalf("ticker should keep one pending timer, got %d", c.PendingTimers())
	}
	tk.Stop()
	if c.PendingTimers() != 0 {
		t.Fatalf("ticker Stop should cancel its timer, got %d pending", c.PendingTimers())
	}
	tk.Reset(3 * time.Second)
	if err := c.Advance(3 * time.Second); err != nil {
		t.Fatal(err)
	}
	select {
	case <-tk.C:
	default:
		t.Fatal("ticker did not tick after Reset")
	}
}

func TestSinceAndUntil(t *testing.T) {
	c := New(time.Date(2027, 1, 1, 0, 0, 0, 0, time.UTC))
	start := c.Now()
	if err := c.Advance(90 * time.Second); err != nil {
		t.Fatal(err)
	}
	if got := c.Since(start); got != 90*time.Second {
		t.Fatalf("Since = %v, want 90s", got)
	}
	if got := c.Until(start.Add(2 * time.Minute)); got != 30*time.Second {
		t.Fatalf("Until = %v, want 30s", got)
	}
	// Rollback affects wall-based Since, not monotonic.
	if err := c.RewindWall(60 * time.Second); err != nil {
		t.Fatal(err)
	}
	if got := c.Since(start); got != 30*time.Second {
		t.Fatalf("Since after rollback = %v, want 30s", got)
	}
	if c.Monotonic() != 90*time.Second {
		t.Fatalf("monotonic = %v, want 90s", c.Monotonic())
	}
}
