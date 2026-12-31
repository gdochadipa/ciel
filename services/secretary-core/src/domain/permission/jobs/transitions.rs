use super::*;

impl JobChange {
    pub(super) fn validate(&self) -> Result<(), CoreError> {
        match self {
            Self::Reserve {
                action,
                cost,
                intent_digest,
            } if !cost.valid_reservation(*action) || !is_digest(intent_digest) => Err(invalid()),
            Self::Checkpoint { reservation_id, .. } if !valid_id(reservation_id) => Err(invalid()),
            _ => Ok(()),
        }
    }
}

impl Job {
    pub(crate) fn queue(
        job_id: String,
        grant: Grant,
        scope: PermissionScope,
        objective: String,
        limits: JobBudget,
    ) -> Result<Self, CoreError> {
        if !includes(&grant.scope, &scope) {
            return Err(forbidden());
        }
        let job = Self {
            job_id,
            resource_id: grant.resource.resource_id,
            grant_id: grant.grant_id,
            binding_digest: grant.resource.binding_digest,
            epoch: grant.resource.epoch,
            grant_scope_digest: grant.scope_digest,
            scope,
            objective,
            limits,
            used: JobBudget::default(),
            revision: 1,
            state: JobState::Queued,
            pending: None,
            checkpoint: None,
            cancelled: false,
        };
        job.validate()?;
        Ok(job)
    }

    pub(crate) fn validate(&self) -> Result<(), CoreError> {
        validate_scope(&self.scope)?;
        if !is_digest(&self.job_id)
            || !valid_id(&self.resource_id)
            || !valid_id(&self.grant_id)
            || !is_digest(&self.binding_digest)
            || !is_digest(&self.grant_scope_digest)
            || self.epoch < 0
            || self.revision < 1
            || !text(&self.objective, 1024)
            || !self.limits.valid_limits()
            || self.pending.is_some() != matches!(self.state, JobState::Running | JobState::Unknown)
            || (self.cancelled && !matches!(self.state, JobState::Cancelled | JobState::Unknown))
            || (self.state == JobState::Cancelled && !self.cancelled)
            || (matches!(self.state, JobState::Running | JobState::Queued)
                && !self.used.fits(self.limits))
        {
            return Err(invalid());
        }
        for reservation in self
            .pending
            .iter()
            .chain(self.checkpoint.iter().map(|c| &c.reservation))
        {
            if !valid_id(&reservation.reservation_id)
                || !is_digest(&reservation.intent_digest)
                || !self.scope.actions.contains(&reservation.action)
                || !reservation.cost.valid_reservation(reservation.action)
                || !reservation.cost.fits(self.used)
                || !reservation.cost.fits(self.limits)
            {
                return Err(invalid());
            }
        }
        if let Some(checkpoint) = &self.checkpoint {
            if !checkpoint.actual.fits(self.used)
                || (checkpoint.outcome == JobOutcome::Unknown
                    && (self.state != JobState::Unknown
                        || self.pending.as_ref() != Some(&checkpoint.reservation)))
            {
                return Err(invalid());
            }
        }
        Ok(())
    }

    /// Every link to the admitted grant must preserve the original authority.
    pub(crate) fn check_binding(&self, grant: &Grant) -> Result<(), CoreError> {
        if self.resource_id != grant.resource.resource_id
            || self.epoch != grant.resource.epoch
            || self.binding_digest != grant.resource.binding_digest
            || self.grant_scope_digest != grant.scope_digest
            || !includes(&grant.scope, &self.scope)
        {
            return Err(forbidden());
        }
        Ok(())
    }

    fn has_capacity(&self) -> bool {
        let read = self.used.read_calls < self.limits.read_calls;
        let write = self.scope.actions.len() > 1
            && self.used.write_attempts < self.limits.write_attempts
            && self.used.recovery_calls < self.limits.recovery_calls;
        self.used.active_ms < self.limits.active_ms && (read || write)
    }

    fn advance(&mut self) -> Result<(), CoreError> {
        self.revision = self.revision.checked_add(1).ok_or_else(conflict)?;
        self.validate()
    }

    /// An interrupted reservation stays charged and blocks new work on its file.
    pub(crate) fn recover(&mut self) -> Result<(), CoreError> {
        if self.state != JobState::Running {
            return Err(conflict());
        }
        self.state = JobState::Unknown;
        self.advance()
    }

    pub(crate) fn update(&mut self, request_id: &str, change: JobChange) -> Result<(), CoreError> {
        match change {
            JobChange::Reserve {
                action,
                cost,
                intent_digest,
            } if self.state == JobState::Queued => {
                if !self.scope.actions.contains(&action) {
                    return Err(forbidden());
                }
                let used = self.used.combine(cost, u64::saturating_add);
                if used.fits(self.limits) {
                    self.used = used;
                    self.pending = Some(Reservation {
                        reservation_id: request_id.to_owned(),
                        intent_digest,
                        action,
                        cost,
                    });
                    self.state = JobState::Running;
                } else {
                    self.state = JobState::Paused;
                }
            }
            JobChange::Checkpoint {
                reservation_id,
                actual,
                outcome,
            } => {
                self.settle(&reservation_id, actual, outcome)?;
            }
            JobChange::Cancel if !self.cancelled && self.state != JobState::Completed => {
                self.cancelled = true;
                self.state = if self.pending.is_some() {
                    JobState::Unknown
                } else {
                    JobState::Cancelled
                };
            }
            JobChange::Resume
                if self.state == JobState::Paused
                    && self.used.fits(self.limits)
                    && self.has_capacity()
                    && self
                        .checkpoint
                        .as_ref()
                        .is_none_or(|c| c.actual.fits(c.reservation.cost)) =>
            {
                self.state = JobState::Queued;
            }
            _ => return Err(conflict()),
        }
        self.advance()
    }

    fn settle(
        &mut self,
        reservation_id: &str,
        actual: JobBudget,
        outcome: JobOutcome,
    ) -> Result<(), CoreError> {
        let pending = self
            .pending
            .as_ref()
            .filter(|p| p.reservation_id == reservation_id)
            .ok_or_else(conflict)?;
        // Reserve once, then charge only additional observed usage. A later observation
        // must never replace an earlier one with smaller counters.
        let previous = self
            .checkpoint
            .as_ref()
            .filter(|c| c.reservation.reservation_id == reservation_id);
        let prior = previous.map_or(JobBudget::default(), |c| c.actual);
        if !prior.fits(actual) || (previous.is_some() && outcome == JobOutcome::Unknown) {
            return Err(conflict());
        }
        let charged = pending.cost.combine(prior, u64::max);
        let excess = actual.combine(charged, u64::saturating_sub);
        // Preserve reported usage even on an extreme overrun. Saturation is
        // strictly above any admissible limit and cannot restore capacity.
        self.used = self.used.combine(excess, u64::saturating_add);
        self.checkpoint = Some(Checkpoint {
            reservation: pending.clone(),
            actual,
            outcome,
        });
        self.state = if outcome == JobOutcome::Unknown {
            JobState::Unknown
        } else if self.cancelled {
            JobState::Cancelled
        } else if !actual.fits(pending.cost) {
            JobState::Paused
        } else if outcome == JobOutcome::Complete {
            JobState::Completed
        } else if !self.has_capacity() {
            JobState::Paused
        } else {
            JobState::Queued
        };
        if outcome != JobOutcome::Unknown {
            self.pending = None;
        }
        Ok(())
    }
}
