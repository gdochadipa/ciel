use super::{Deserialize, PermissionAction, Serialize};

/// Per-objective limits or usage in named units. Zero is only valid for unused cost fields.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobBudget {
    pub read_calls: u64,
    pub write_attempts: u64,
    pub rows: u64,
    pub bytes: u64,
    pub changed_cells: u64,
    pub recovery_calls: u64,
    pub active_ms: u64,
}

impl JobBudget {
    fn units(self) -> [u64; 7] {
        [
            self.read_calls,
            self.write_attempts,
            self.rows,
            self.bytes,
            self.changed_cells,
            self.recovery_calls,
            self.active_ms,
        ]
    }

    pub(super) fn valid_limits(self) -> bool {
        self.units().iter().all(|&n| n > 0 && n <= i64::MAX as u64)
    }

    pub(super) fn fits(self, ceiling: Self) -> bool {
        self.units()
            .into_iter()
            .zip(ceiling.units())
            .all(|(n, cap)| n <= cap)
    }

    pub(super) fn valid_reservation(self, action: PermissionAction) -> bool {
        self.active_ms > 0
            && self.units().into_iter().all(|n| n <= i64::MAX as u64)
            && match action {
                PermissionAction::Read => {
                    self.read_calls > 0 && self.write_attempts == 0 && self.changed_cells == 0
                }
                _ => self.write_attempts > 0 && self.recovery_calls > 0,
            }
    }

    pub(super) fn combine(self, other: Self, apply: impl Fn(u64, u64) -> u64) -> Self {
        Self {
            read_calls: apply(self.read_calls, other.read_calls),
            write_attempts: apply(self.write_attempts, other.write_attempts),
            rows: apply(self.rows, other.rows),
            bytes: apply(self.bytes, other.bytes),
            changed_cells: apply(self.changed_cells, other.changed_cells),
            recovery_calls: apply(self.recovery_calls, other.recovery_calls),
            active_ms: apply(self.active_ms, other.active_ms),
        }
    }
}
