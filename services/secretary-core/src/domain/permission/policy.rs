use super::*;

pub(crate) const MAX_DELIVERIES: i64 = 16;

pub(crate) fn validate_clock(now: i64, last_observed_at: i64) -> Result<(), CoreError> {
    if DateTime::<Utc>::from_timestamp(now, 0).is_none() || now <= 0 {
        return Err(CoreError(
            ErrorKind::Unavailable,
            "permission_clock_invalid",
        ));
    }
    if now < last_observed_at {
        return Err(CoreError(
            ErrorKind::Unavailable,
            "permission_clock_regressed",
        ));
    }
    Ok(())
}

impl ResourceDefinition {
    pub(crate) fn binding_digest(&self, binding: &PermissionBinding) -> String {
        request_digest(
            "ciel.permission.resource.v1",
            &json!({
                "binding": binding, "physical_id": self.physical_id, "principal": self.principal
            }),
        )
    }

    pub(crate) fn register(
        self,
        binding: &PermissionBinding,
        previous: Option<Resource>,
        alias_physical: Option<&str>,
        fresh_id: String,
    ) -> Result<(Resource, bool), CoreError> {
        if alias_physical.is_some_and(|physical| physical != self.physical_id) {
            return Err(CoreError(ErrorKind::Conflict, "permission_alias_conflict"));
        }
        let rebound = previous
            .as_ref()
            .is_some_and(|resource| resource.definition.principal != self.principal);
        let epoch = match &previous {
            Some(resource) if rebound => resource.next_epoch()?,
            Some(resource) => resource.epoch,
            None => 0,
        };
        let binding_digest = self.binding_digest(binding);
        Ok((
            Resource {
                resource_id: previous.map_or(fresh_id, |resource| resource.resource_id),
                definition: self,
                epoch,
                binding_digest,
            },
            rebound,
        ))
    }
}
impl Resource {
    pub(crate) fn next_epoch(&self) -> Result<i64, CoreError> {
        // Retain the established journal error for an exhausted persisted epoch.
        self.epoch
            .checked_add(1)
            .ok_or(CoreError(ErrorKind::Unavailable, "journal_unavailable"))
    }
}
impl ProposalRequest {
    pub(crate) fn prepare(&mut self, now: i64, timezone: &str) -> Result<(), CoreError> {
        self.route.validate()?;
        self.scope.validate()?;
        self.scope.canonicalize();
        if !valid_id(&self.request_id) || !valid_id(&self.resource_id) {
            return Err(invalid());
        }
        grant_expiry(now, timezone)?;
        Ok(())
    }

    pub(crate) fn preview(
        self,
        binding: &PermissionBinding,
        current: Resource,
        previous: Option<&Grant>,
        now: i64,
        timezone: &str,
        requires_reply: bool,
    ) -> Result<Proposal, CoreError> {
        let scope_digest = scope_digest(binding, &current, &self.scope);
        if self.renew
            && previous.is_none_or(|grant| {
                grant.resource.epoch != current.epoch || grant.scope_digest != scope_digest
            })
        {
            return Err(CoreError(
                ErrorKind::Conflict,
                "permission_renewal_scope_mismatch",
            ));
        }
        let mut proposal = Proposal {
            proposal_id: self.request_id.clone(),
            timezone: timezone.into(),
            resource: current,
            request: self,
            scope_digest,
            proposal_digest: String::new(),
            created_at: now,
            expires_at: now.checked_add(PROPOSAL_SECONDS).ok_or_else(invalid)?,
            expected_head: previous.map(|grant| grant.grant_id.clone()),
            requires_reply,
        };
        proposal.proposal_digest = proposal.seal();
        Ok(proposal)
    }
}
impl Proposal {
    pub(crate) fn delivery_preparation(
        &self,
        state: ProposalState,
        now: i64,
    ) -> Result<DeliveryReceipt, CoreError> {
        if now >= self.expires_at {
            return Err(CoreError(
                ErrorKind::Conflict,
                "permission_proposal_expired",
            ));
        }
        let delivery = DeliveryReceipt {
            delivery_id: format!(
                "prepare-{}",
                request_digest("ciel.permission.prepare.v1", &self.proposal_id)
            ),
            proposal_id: self.proposal_id.clone(),
            route: self.request.route.clone(),
            scope_digest: self.scope_digest.clone(),
            proposal_digest: self.proposal_digest.clone(),
            state: DeliveryState::Unknown,
            message_id: None,
        };
        delivery.authorize(self, state)?;
        Ok(delivery)
    }

    pub(crate) fn replacement(
        &self,
        replace_pending: bool,
        now: i64,
    ) -> Result<ProposalState, CoreError> {
        if now >= self.expires_at {
            Ok(ProposalState::Expired)
        } else if replace_pending {
            Ok(ProposalState::Cancelled)
        } else {
            Err(CoreError(
                ErrorKind::Conflict,
                "permission_proposal_pending",
            ))
        }
    }

    pub(crate) fn correlates(&self, reply: &OwnerReply, sent: &[DeliveryReceipt]) -> bool {
        sent.iter().any(|delivery| {
            delivery.state == DeliveryState::Sent
                && delivery.matches(self)
                && delivery.message_id.is_some()
                && (reply.reply_to.is_none() || reply.reply_to == delivery.message_id)
        }) && self.request.route == reply.route
            && (reply.reply_to.is_some() || !self.requires_reply)
    }

    pub(crate) fn accepted_grant(
        &self,
        resource: Resource,
        receipt_id: &str,
        grant_id: String,
        now: i64,
    ) -> Result<Grant, CoreError> {
        Ok(Grant {
            grant_id,
            resource,
            source_receipt_id: receipt_id.into(),
            scope: self.request.scope.clone(),
            scope_digest: self.scope_digest.clone(),
            renewed_from: if self.request.renew {
                self.expected_head.clone()
            } else {
                None
            },
            starts_at: now,
            expires_at: grant_expiry(now, &self.timezone)?,
            calendar_months: GRANT_MONTHS,
            timezone: self.timezone.clone(),
        })
    }
}
impl DeliveryReceipt {
    pub(crate) fn validate(&self) -> Result<(), CoreError> {
        self.route.validate()?;
        if !valid_id(&self.delivery_id)
            || self.message_id.as_ref().is_some_and(|message| {
                message.is_empty() || message.len() > 256 || message.chars().any(char::is_control)
            })
            || (self.state == DeliveryState::Sent && self.message_id.is_none())
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub(crate) fn check_capacity(count: i64) -> Result<(), CoreError> {
        if count >= MAX_DELIVERIES {
            return Err(CoreError(ErrorKind::Conflict, "permission_delivery_limit"));
        }
        Ok(())
    }

    pub(crate) fn matches(&self, proposal: &Proposal) -> bool {
        self.proposal_id == proposal.proposal_id
            && self.route == proposal.request.route
            && self.scope_digest == proposal.scope_digest
            && self.proposal_digest == proposal.proposal_digest
    }

    pub(crate) fn authorize(
        &self,
        proposal: &Proposal,
        state: ProposalState,
    ) -> Result<(), CoreError> {
        if state != ProposalState::Pending || !self.matches(proposal) {
            return Err(CoreError(
                ErrorKind::Conflict,
                "permission_delivery_mismatch",
            ));
        }
        Ok(())
    }
}
