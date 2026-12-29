package timefault

import (
	"testing"
	"time"
)

func TestAdvanceMovesWallAndMonotonicTogether(t *testing.T) {
	c := New(time.Date(2027, 1, 1, 0, 0, 0, 0, time.UTC))
	if err := c.Advance(5 * time.Minute); err != nil {
		t.Fatal(err)
	}
	if got := c.Now().Format(time.RFC3339); got != "2027-01-01T00:05:00Z" {
		t.Fatalf("wall = %s", got)
	}
	if got := c.Monotonic(); got != 5*time.Minute {
		t.Fatalf("monotonic = %v", got)
	}
}

func TestWallRollbackNeverMovesMonotonicBackwards(t *testing.T) {
	c, _ := FromRFC3339("2027-01-01T01:00:00Z")
	_ = c.Advance(time.Minute)
	mono := c.Monotonic()
	if err := c.RewindWall(2 * time.Hour); err != nil {
		t.Fatal(err)
	}
	if got := c.Now().Format(time.RFC3339); got != "2026-12-31T23:01:00Z" {
		t.Fatalf("wall = %s", got)
	}
	if c.Monotonic() != mono {
		t.Fatalf("monotonic moved: %v -> %v", mono, c.Monotonic())
	}
	_ = c.JumpWall(-time.Hour)
	_ = c.SetWall(time.Date(2027, 1, 1, 0, 0, 0, 0, time.UTC))
	if c.Monotonic() != mono {
		t.Fatalf("monotonic moved after jump/set: %v", c.Monotonic())
	}
}

func TestFreezeRateAndDrift(t *testing.T) {
	c, _ := FromRFC3339("2027-01-01T00:00:00Z")
	c.Freeze()
	_ = c.Tick(10 * time.Second)
	if c.Monotonic() != 0 {
		t.Fatalf("frozen tick moved clock: %v", c.Monotonic())
	}
	c.Unfreeze()
	_ = c.SetRate(2.0)
	_ = c.Tick(10 * time.Second)
	if c.Monotonic() != 20*time.Second {
		t.Fatalf("2x rate: %v", c.Monotonic())
	}
	_ = c.SetRate(1.0)
	_ = c.SetDriftPpm(-100_000)
	_ = c.Tick(10 * time.Second)
	if c.Monotonic() != 29*time.Second {
		t.Fatalf("90%% effective: %v", c.Monotonic())
	}
}

func TestTimersFireAtExactDueInstants(t *testing.T) {
	c, _ := FromRFC3339("2027-01-01T00:00:00Z")
	var log []string
	c.ScheduleAfter(5*time.Second, func() { log = append(log, "t5@"+c.Monotonic().String()) })
	c.ScheduleAfter(time.Second, func() { log = append(log, "t1@"+c.Monotonic().String()) })
	c.ScheduleAfter(time.Second, func() { log = append(log, "t1b@"+c.Monotonic().String()) })
	_ = c.Advance(10 * time.Second)
	want := []string{"t1@1s", "t1b@1s", "t5@5s"}
	if len(log) != len(want) {
		t.Fatalf("log = %v", log)
	}
	for i := range want {
		if log[i] != want[i] {
			t.Fatalf("log[%d] = %q, want %q", i, log[i], want[i])
		}
	}
	if c.Monotonic() != 10*time.Second {
		t.Fatalf("final monotonic = %v", c.Monotonic())
	}
}

func TestIntervalTimerAndCancel(t *testing.T) {
	c, _ := FromRFC3339("2027-01-01T00:00:00Z")
	var ticks []time.Duration
	var id TimerID
	id = c.ScheduleEvery(time.Second, func() {
		ticks = append(ticks, c.Monotonic())
		if len(ticks) == 3 {
			c.CancelTimer(id)
		}
	})
	_ = c.Advance(10 * time.Second)
	if len(ticks) != 3 || ticks[0] != time.Second || ticks[1] != 2*time.Second || ticks[2] != 3*time.Second {
		t.Fatalf("ticks = %v", ticks)
	}
	if c.PendingTimers() != 0 {
		t.Fatalf("pending = %d", c.PendingTimers())
	}
}

func TestTimezonesAndDST(t *testing.T) {
	ny, err := time.LoadLocation("America/New_York")
	if err != nil {
		t.Skipf("tzdata unavailable: %v", err)
	}
	c, _ := FromRFC3339("2027-03-14T06:30:00Z")
	if got := c.NowIn(ny).Format("2006-01-02T15:04:05-07:00"); got != "2027-03-14T01:30:00-05:00" {
		t.Fatalf("local = %s", got)
	}
	// 2027-03-14T07:00:00Z is 03:00 EDT after the spring-forward gap.
	_ = c.Advance(30 * time.Minute)
	if got := c.NowIn(ny).Format("2006-01-02T15:04:05-07:00"); got != "2027-03-14T03:00:00-04:00" {
		t.Fatalf("local after DST = %s", got)
	}
}

func Test2038Boundary(t *testing.T) {
	c, _ := FromRFC3339("2038-01-19T03:14:07Z")
	if !c.FitsInt32() || c.OverflowsInt32() {
		t.Fatal("boundary timestamp should fit int32")
	}
	_ = c.Advance(time.Second)
	if c.UnixTimestamp() != 2147483648 || !c.OverflowsInt32() || c.FitsInt32() {
		t.Fatalf("ts=%d fits=%v", c.UnixTimestamp(), c.FitsInt32())
	}
}

func TestFromEnvironment(t *testing.T) {
	c, err := FromEnvironment(map[string]string{
		"TIMEFAULT_WALL_TIME":    "2027-01-01T00:30:00+00:00",
		"TIMEFAULT_MONOTONIC_NS": "3600000000000",
		"TIMEFAULT_TIMEZONE":     "Europe/Berlin",
	})
	if err != nil {
		t.Fatal(err)
	}
	if got := c.NowIn(nil).Format("2006-01-02T15:04:05-07:00"); got != "2027-01-01T01:30:00+01:00" {
		t.Fatalf("local = %s", got)
	}
	if c.Monotonic() != time.Hour {
		t.Fatalf("monotonic = %v", c.Monotonic())
	}
	if none, err := FromEnvironment(map[string]string{}); none != nil || err != nil {
		t.Fatalf("expected nil,nil; got %v,%v", none, err)
	}
}

func TestHistoryRecordsMutations(t *testing.T) {
	c, _ := FromRFC3339("2027-01-01T00:00:00Z")
	_ = c.Advance(time.Second)
	_ = c.RewindWall(500 * time.Millisecond)
	h := c.History()
	if len(h) != 2 || h[0].Kind != "advance" || h[1].Kind != "rewind" {
		t.Fatalf("history = %+v", h)
	}
	if h[1].MonotonicAfter != time.Second {
		t.Fatalf("monotonic after rewind = %v", h[1].MonotonicAfter)
	}
}

func TestNegativeTimestamps(t *testing.T) {
	c, _ := FromRFC3339("1969-12-31T23:59:59Z")
	if c.UnixTimestamp() != -1 {
		t.Fatalf("ts = %d", c.UnixTimestamp())
	}
	if got := c.Now().Format(time.RFC3339); got != "1969-12-31T23:59:59Z" {
		t.Fatalf("now = %s", got)
	}
}
