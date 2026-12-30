use super::*;

fn milliseconds(value: u64) -> Duration {
    Duration::from_millis(value)
}

#[test]
fn same_deadline_tasks_run_in_enqueue_order() {
    let mut scheduler = EventLoopScheduler::new();
    scheduler.queue_task(TaskSource::Timer, milliseconds(10), "first");
    scheduler.queue_task(TaskSource::Networking, milliseconds(10), "second");
    scheduler.queue_task(TaskSource::UserInteraction, milliseconds(10), "third");
    scheduler.advance_to(milliseconds(10));

    let mut observed = Vec::new();
    while scheduler
        .run_one_task(|_, work| {
            if let ScheduledWork::Task(task) = work {
                observed.push(task.payload);
            }
        })
        .is_some()
    {}

    assert_eq!(observed, ["first", "second", "third"]);
}

#[test]
fn recursively_queued_microtasks_run_before_the_next_task() {
    let mut scheduler = EventLoopScheduler::new();
    scheduler.queue_task(TaskSource::Lifecycle, Duration::ZERO, "first task");
    scheduler.queue_task(TaskSource::Lifecycle, Duration::ZERO, "second task");
    let mut observed = Vec::new();

    let summary = scheduler
        .run_one_task(|scheduler, work| match work {
            ScheduledWork::Task(task) => {
                observed.push(task.payload);
                scheduler.queue_microtask("first microtask");
            }
            ScheduledWork::Microtask(microtask) => {
                observed.push(microtask);
                if microtask == "first microtask" {
                    scheduler.queue_microtask("recursive microtask");
                }
            }
        })
        .expect("the first task should be ready");

    assert_eq!(summary.microtasks_run, 2);
    assert_eq!(
        observed,
        ["first task", "first microtask", "recursive microtask"]
    );

    scheduler.run_one_task(|_, work| {
        if let ScheduledWork::Task(task) = work {
            observed.push(task.payload);
        }
    });
    assert_eq!(observed.last(), Some(&"second task"));
}

#[test]
fn cancelled_tasks_are_skipped() {
    let mut scheduler = EventLoopScheduler::new();
    let cancelled = scheduler.queue_task(TaskSource::Timer, milliseconds(5), "cancelled");
    scheduler.queue_task(TaskSource::Timer, milliseconds(5), "survivor");

    assert!(scheduler.cancel(cancelled));
    assert!(!scheduler.cancel(cancelled));
    assert_eq!(scheduler.pending_task_count(), 1);
    scheduler.advance_to(milliseconds(5));

    let mut observed = Vec::new();
    scheduler.run_one_task(|_, work| {
        if let ScheduledWork::Task(task) = work {
            observed.push(task.payload);
        }
    });
    assert_eq!(observed, ["survivor"]);
    assert_eq!(scheduler.pending_task_count(), 0);
}

#[test]
fn repeating_tasks_reschedule_without_starving_ready_work() {
    let mut scheduler = EventLoopScheduler::new();
    let repeating = scheduler.queue_repeating_task(
        TaskSource::Timer,
        Duration::ZERO,
        milliseconds(10),
        "repeat",
    );
    scheduler.queue_task(TaskSource::Lifecycle, Duration::ZERO, "ready task");
    let mut observed = Vec::new();

    for _ in 0..2 {
        scheduler.run_one_task(|_, work| {
            if let ScheduledWork::Task(task) = work {
                observed.push(task.payload);
            }
        });
    }
    assert_eq!(observed, ["repeat", "ready task"]);

    scheduler.advance_to(milliseconds(10));
    scheduler.run_one_task(|_, work| {
        if let ScheduledWork::Task(task) = work {
            observed.push(task.payload);
        }
    });
    assert_eq!(observed, ["repeat", "ready task", "repeat"]);

    assert!(scheduler.cancel(repeating));
    scheduler.advance_to(milliseconds(20));
    assert!(scheduler.run_one_task(|_, _| {}).is_none());
}

#[test]
fn render_requests_are_explicit_and_coalesced() {
    let mut scheduler = EventLoopScheduler::new();
    scheduler.queue_task(TaskSource::DomManipulation, Duration::ZERO, "mutation");

    let summary = scheduler
        .run_one_task(|scheduler, work| match work {
            ScheduledWork::Task(_) => {
                assert!(scheduler.request_render());
                assert!(!scheduler.request_render());
                scheduler.queue_microtask("another mutation");
            }
            ScheduledWork::Microtask(_) => {
                assert!(!scheduler.request_render());
            }
        })
        .expect("the mutation task should be ready");

    assert_eq!(summary.microtasks_run, 1);
    assert!(scheduler.render_requested());
    assert!(scheduler.take_render_request());
    assert!(!scheduler.take_render_request());
}

#[test]
fn monotonic_time_never_moves_backward() {
    let mut scheduler = EventLoopScheduler::<()>::new();
    scheduler.advance_to(milliseconds(20));
    scheduler.advance_to(milliseconds(5));
    assert_eq!(scheduler.now(), milliseconds(20));
}

#[test]
fn clearing_the_scheduler_cancels_all_document_work() {
    let mut scheduler = EventLoopScheduler::new();
    scheduler.queue_task(TaskSource::Networking, Duration::ZERO, "task");
    scheduler.queue_microtask("microtask");
    scheduler.request_render();

    scheduler.clear();

    assert_eq!(scheduler.pending_task_count(), 0);
    assert_eq!(scheduler.pending_microtask_count(), 0);
    assert!(!scheduler.render_requested());
    assert!(scheduler.run_one_task(|_, _| {}).is_none());
}

fn run_ready(scheduler: &mut EventLoopScheduler<&'static str>) -> Vec<&'static str> {
    let mut order = Vec::new();
    while scheduler
        .run_one_task(|_, work| {
            if let ScheduledWork::Task(task) = work {
                order.push(task.payload);
            }
        })
        .is_some()
    {}
    order
}

/// A live player feeds its decoder from source buffer tasks while the page still works through
/// what it queued during its start.
#[test]
fn ready_source_buffer_tasks_run_before_the_backlog_and_keep_their_order() {
    let mut scheduler = EventLoopScheduler::new();
    scheduler.queue_task(TaskSource::Timer, Duration::ZERO, "timer 1");
    scheduler.queue_task(TaskSource::Timer, Duration::ZERO, "timer 2");
    scheduler.advance_to(Duration::from_secs(1));
    scheduler.queue_task(TaskSource::MediaElement, Duration::ZERO, "event");
    scheduler.queue_task(TaskSource::SourceBuffer, Duration::ZERO, "buffer 1");
    scheduler.queue_task(TaskSource::SourceBuffer, Duration::ZERO, "buffer 2");
    scheduler.queue_task(TaskSource::SourceBuffer, Duration::from_secs(1), "later");
    assert_eq!(scheduler.next_due_time(), Some(Duration::ZERO));
    assert_eq!(scheduler.ready_source(), Some(TaskSource::SourceBuffer));
    assert_eq!(
        run_ready(&mut scheduler),
        ["buffer 1", "buffer 2", "timer 1", "timer 2", "event"]
    );
    assert_eq!(scheduler.next_due_time(), Some(Duration::from_secs(2)));
}

#[test]
fn a_stream_of_source_buffer_tasks_does_not_starve_other_tasks() {
    let mut scheduler = EventLoopScheduler::new();
    scheduler.queue_task(TaskSource::Timer, Duration::ZERO, "timer");
    scheduler.queue_task(TaskSource::Networking, Duration::ZERO, "network");
    for _ in 0..3 * MAX_BUFFER_TASKS_AHEAD {
        scheduler.queue_task(TaskSource::SourceBuffer, Duration::ZERO, "buffer");
    }
    let order = run_ready(&mut scheduler);
    let position = |wanted| order.iter().position(|name| *name == wanted);
    assert_eq!(position("timer"), Some(MAX_BUFFER_TASKS_AHEAD));
    assert_eq!(position("network"), Some(2 * MAX_BUFFER_TASKS_AHEAD + 1));
    assert_eq!(order.len(), 3 * MAX_BUFFER_TASKS_AHEAD + 2);
}
