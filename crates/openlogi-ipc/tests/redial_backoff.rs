//! The redial schedule for a broken observe channel.

#![expect(
    clippy::tests_outside_test_module,
    reason = "integration test file; the test fns live at file scope"
)]

use openlogi_ipc::client::RedialBackoff;

#[test]
fn schedule_doubles_then_caps() {
    let mut backoff = RedialBackoff::default();
    let delays: Vec<u128> = (0..8).map(|_| backoff.next_delay().as_millis()).collect();
    assert_eq!(
        delays,
        [250, 500, 1000, 2000, 4000, 5000, 5000, 5000],
        "250 ms doubling, capped at 5 s"
    );
}

#[test]
fn a_healthy_channel_restarts_the_schedule() {
    let mut backoff = RedialBackoff::default();
    for _ in 0..4 {
        backoff.next_delay();
    }
    backoff.reset();
    assert_eq!(backoff.next_delay(), RedialBackoff::INITIAL);
}
