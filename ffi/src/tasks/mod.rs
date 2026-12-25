//! Tasks for Swift: the page the main window shows and its records.

mod handle;
mod mail;
mod records;

pub(crate) use handle::Run;
pub use handle::{TasksHandle, TasksKeyKind, TasksSink};
pub use mail::{NewTaskData, TaskDayData, TaskListChoiceData, TaskStripData};
pub use records::*;
