package com.timefault.junit5;

import java.lang.annotation.ElementType;
import java.lang.annotation.Inherited;
import java.lang.annotation.Retention;
import java.lang.annotation.RetentionPolicy;
import java.lang.annotation.Target;

/**
 * Configures the {@link VirtualClock} injected by {@link TimeFaultExtension}.
 *
 * <p>Resolution order for each value: non-empty annotation attribute, then the
 * {@code TIMEFAULT_WALL_TIME} / {@code TIMEFAULT_TIMEZONE} /
 * {@code TIMEFAULT_MONOTONIC_NS} environment variables set by
 * {@code timefault run -- <cmd>}, then the defaults
 * {@code 2027-01-01T00:00:00Z}, {@code UTC}, {@code 0}.
 */
@Retention(RetentionPolicy.RUNTIME)
@Target({ElementType.TYPE, ElementType.METHOD})
@Inherited
public @interface TimeFaultClock {
    /** Initial virtual wall time (RFC 3339 with offset). Empty means use env/default. */
    String start() default "";

    /** IANA timezone id. Empty means use env/default. */
    String timezone() default "";

    /** Initial virtual monotonic clock in nanoseconds. Negative means use env/default. */
    long monotonicStartNanos() default -1L;
}
