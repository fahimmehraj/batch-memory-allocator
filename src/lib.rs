pub mod checker;
pub mod prefix_scan;
mod segment_tree;
pub mod sequential;

/// A half-open memory interval (start, end, is_free).
pub type Interval = (usize, usize, bool);
