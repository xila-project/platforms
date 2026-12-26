//! A log of the tasks that hold their executor for a long time.
//!
//! All tasks of an executor wait while one task runs. [`log_long_polls`] reads
//! the task metrics of Core and names the task of each long poll.
//!
//! Limitations:
//!
//! - Core keeps only the longest poll of each task. The log shows a poll only
//!   when it is longer than each earlier poll of the same task.
//! - Core deletes the counters of a task when the task ends. The log does not
//!   show a long poll of a task that ends before the next sample.
//! - The executor can run several tasks before it returns to its main loop. A
//!   measurement around the executor can thus be longer than each line here.

use alloc::vec::Vec;
use core::time::Duration;

use task::{
    Manager,
    metrics::{MetricsError, TaskMetrics},
};

/// A longer poll appears in the log.
pub const THRESHOLD: Duration = Duration::from_millis(5);

const SAMPLE_PERIOD_MILLISECONDS: u64 = 100;

/// Logs each new longest poll of a task that is longer than [`THRESHOLD`].
///
/// The function returns only when Core has no task metrics.
pub async fn log_long_polls(manager: &Manager) {
    let mut previous = Vec::new();
    let mut current = Vec::new();
    loop {
        embassy_time::Timer::after_millis(SAMPLE_PERIOD_MILLISECONDS).await;
        match sample(manager, &mut current) {
            Ok(()) => {}
            Err(MetricsError::Busy) => continue,
            Err(MetricsError::Unavailable) => return,
        }
        for record in new_long_polls(&previous, &current) {
            // The task can end after the sample.
            let name = manager.get_name(record.identifier).unwrap_or_default();
            log::warning!(
                "Long poll: {} us in task {} ({name})",
                record.longest_poll_nanoseconds / 1000,
                record.identifier
            );
        }
        core::mem::swap(&mut previous, &mut current);
    }
}

fn sample(manager: &Manager, tasks: &mut Vec<TaskMetrics>) -> Result<(), MetricsError> {
    let count = manager.sample_metrics(&mut [], &mut [])?.task_count;
    tasks.resize(count, TaskMetrics::default());
    let count = manager.sample_metrics(&mut [], tasks)?.task_count;
    tasks.truncate(count);
    Ok(())
}

/// The records of `current` with a longest poll above [`THRESHOLD`] that
/// `previous` does not have.
fn new_long_polls<'a>(
    previous: &'a [TaskMetrics],
    current: &'a [TaskMetrics],
) -> impl Iterator<Item = &'a TaskMetrics> {
    current.iter().filter(|record| {
        let reported = previous
            .iter()
            .find(|other| {
                other.identifier == record.identifier && other.generation == record.generation
            })
            .map_or(0, |other| other.longest_poll_nanoseconds);
        u128::from(record.longest_poll_nanoseconds) > THRESHOLD.as_nanos().max(reported.into())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use task::TaskIdentifier;

    fn record(identifier: u32, generation: u64, milliseconds: u64) -> TaskMetrics {
        TaskMetrics {
            identifier: TaskIdentifier::new(identifier),
            generation,
            longest_poll_nanoseconds: milliseconds * 1_000_000,
            ..TaskMetrics::default()
        }
    }

    #[test]
    fn long_poll_appears_only_when_it_is_new() {
        let previous = [record(1, 1, 95), record(2, 1, 20), record(3, 1, 40)];
        let current = [
            // No change.
            record(1, 1, 95),
            // A longer poll of the same task.
            record(2, 1, 21),
            // A new task that uses the identifier of an ended task.
            record(3, 2, 30),
            // A new task at the threshold, and one above it.
            record(4, 1, 5),
            record(5, 1, 6),
        ];

        let new: Vec<_> = new_long_polls(&previous, &current)
            .map(|record| record.identifier)
            .collect();

        assert_eq!(new, [2, 3, 5].map(TaskIdentifier::new));
    }
}
