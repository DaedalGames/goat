//! Provider-neutral spawn input validation and status-update helpers shared by cloud drivers.

use goat2_contracts::{CloudAgentLifecycle, CloudAgentModel, CloudAgentSpawnRequest};

use crate::drivers::{DriverError, SessionUpdate};

/// The state of a session its provider does not report to GOAT. Idle, and without an active run.
pub(in crate::drivers) fn not_reported(message: &str) -> SessionUpdate {
    SessionUpdate {
        lifecycle: Some(CloudAgentLifecycle::Unknown("not_reported".into())),
        message: Some(message.to_owned()),
        is_note: true,
        ..SessionUpdate::default()
    }
}

/// A model name that is passed on as one argument.
pub(in crate::drivers) fn model_of(
    input: &CloudAgentSpawnRequest,
) -> Result<Option<String>, DriverError> {
    let Some(model) = input.model.as_deref().map(str::trim) else {
        return Ok(None);
    };
    if model.is_empty() || model.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(DriverError::Refused(
            "This is not a model name, so nothing was started.".into(),
        ));
    }
    Ok(Some(model.to_owned()))
}

/// An effort level that is passed on as one argument: one of the levels the program takes.
pub(in crate::drivers) fn effort_of(
    input: &CloudAgentSpawnRequest,
    levels: &[&str],
) -> Result<Option<String>, DriverError> {
    let Some(effort) = input.effort.as_deref().map(str::trim) else {
        return Ok(None);
    };
    if levels.contains(&effort) {
        return Ok(Some(effort.to_owned()));
    }
    Err(DriverError::Refused(format!(
        "This is not an effort level the program takes ({}), so nothing was started.",
        levels.join(", ")
    )))
}

/// The models with only the effort levels the program's option takes.
pub(in crate::drivers) fn with_levels(
    mut models: Vec<CloudAgentModel>,
    levels: &[&str],
) -> Vec<CloudAgentModel> {
    for model in &mut models {
        model
            .efforts
            .retain(|effort| levels.contains(&effort.as_str()));
    }
    models
}

pub(in crate::drivers) fn not_offered() -> DriverError {
    DriverError::Refused("The provider does not offer this step.".into())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn spawn_input() -> CloudAgentSpawnRequest {
        serde_json::from_value(json!({ "providerId": "codexCloud", "prompt": "Fix it" })).unwrap()
    }

    #[test]
    fn model_of_accepts_single_token_and_rejects_control_or_whitespace() {
        let mut req = spawn_input();
        assert_eq!(model_of(&req), Ok(None));
        req.model = Some(" gpt-6-luna ".into());
        assert_eq!(model_of(&req), Ok(Some("gpt-6-luna".into())));
        for bad in ["", "   ", "a b", "a\nb", "a\0b"] {
            req.model = Some(bad.into());
            assert!(
                matches!(model_of(&req), Err(DriverError::Refused(_))),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn effort_of_and_with_levels_enforce_allowed_levels() {
        let levels = ["low", "medium", "high"];
        let mut req = spawn_input();
        assert_eq!(effort_of(&req, &levels), Ok(None));
        req.effort = Some(" high ".into());
        assert_eq!(effort_of(&req, &levels), Ok(Some("high".into())));
        req.effort = Some("ultra".into());
        assert!(matches!(
            effort_of(&req, &levels),
            Err(DriverError::Refused(_))
        ));

        let filtered = with_levels(
            vec![CloudAgentModel {
                id: "m".into(),
                label: None,
                efforts: ["low", "ultra", "high"].map(str::to_owned).into(),
            }],
            &levels,
        );
        assert_eq!(filtered[0].efforts, ["low", "high"]);
    }

    #[test]
    fn not_reported_and_not_offered_preserve_exact_semantics() {
        let update = not_reported("offline");
        assert_eq!(
            update.lifecycle,
            Some(CloudAgentLifecycle::Unknown("not_reported".into()))
        );
        assert_eq!(update.message.as_deref(), Some("offline"));
        assert!(update.is_note);
        assert_eq!(
            not_offered(),
            DriverError::Refused("The provider does not offer this step.".into())
        );
    }
}
