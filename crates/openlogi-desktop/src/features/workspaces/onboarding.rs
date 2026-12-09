//! Studio onboarding checklist: the requirements Workspaces cannot run without,
//! with a button into the matching System Settings pane for each unmet one.
//!
//! Status comes from the agent link the rest of the app already reads
//! (`AgentStatus::accessibility_granted`, the same field the Settings
//! permission row uses), so no permission is queried from here.

use gpui::{Context, IntoElement, ParentElement as _, SharedString, Styled as _, div};
use gpui_kit::component::{
    Icon, IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
#[cfg(target_os = "macos")]
use openlogi_permissions::Permission;

use super::WorkspacesView;
use crate::state::{AgentLink, AppState};
use crate::ui::theme::{Palette, Typography as _};
#[cfg(target_os = "macos")]
use crate::windows::permission_helper::{first_missing, guide};

/// Where one requirement stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    /// Met.
    Ready,
    /// Not met: the user has to act.
    Pending,
    /// Not known yet (agent still connecting, or the check does not apply).
    Unknown,
}

/// The requirements shown on the checklist.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Checks {
    /// macOS Accessibility, granted to the agent.
    pub(super) accessibility: Step,
    /// The background agent is running and answering.
    pub(super) agent: Step,
}

/// Derive the checklist from the agent link. Accessibility only applies on macOS.
pub(super) fn checks(link: &AgentLink) -> Checks {
    let accessibility = match link {
        AgentLink::Ready(status) if cfg!(target_os = "macos") => {
            if status.accessibility_granted {
                Step::Ready
            } else {
                Step::Pending
            }
        }
        _ => Step::Unknown,
    };
    let agent = match link {
        AgentLink::Ready(_) => Step::Ready,
        AgentLink::Unreachable { .. } => Step::Pending,
        _ => Step::Unknown,
    };
    Checks {
        accessibility,
        agent,
    }
}

/// Whether the card shows: some requirement is unmet and the user has not dismissed it.
pub(super) fn should_show(checks: Checks, dismissed: bool) -> bool {
    !dismissed && (checks.accessibility == Step::Pending || checks.agent == Step::Pending)
}

fn status_icon(step: Step, pal: &Palette) -> Icon {
    match step {
        Step::Ready => Icon::new(IconName::CircleCheck).text_color(pal.text_primary),
        Step::Pending => Icon::new(IconName::TriangleAlert).text_color(pal.text_danger),
        Step::Unknown => Icon::new(IconName::Info).text_color(pal.text_muted),
    }
}

fn row(
    icon: Icon,
    title: impl Into<SharedString>,
    body: impl Into<SharedString>,
    action: Option<Button>,
    pal: &Palette,
) -> impl IntoElement {
    h_flex()
        .w_full()
        .gap_3()
        .items_start()
        .child(div().pt_0p5().child(icon.size_4()))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(
                    div()
                        .text_body()
                        .text_color(pal.text_primary)
                        .child(title.into()),
                )
                .child(
                    div()
                        .text_caption()
                        .text_color(pal.text_muted)
                        .child(body.into()),
                ),
        )
        .children(action)
}

/// The onboarding card, drawn at the top of the Studio while [`should_show`] holds.
pub(super) fn render_card(
    pal: &Palette,
    checks: Checks,
    cx: &mut Context<WorkspacesView>,
) -> impl IntoElement {
    let mut rows = v_flex().w_full().gap_3();
    #[cfg(target_os = "macos")]
    {
        let action = (checks.accessibility == Step::Pending).then(|| {
            Button::new("onboarding-accessibility")
                .outline()
                .small()
                .label(tr!("workspaces.onboarding.open_accessibility"))
                .on_click(cx.listener(|_, _, _, cx| {
                    // Same entry point as the app's gate button: the pane for the
                    // missing grant, with the helper dropped over it.
                    let missing = AppState::try_global(cx)
                        .and_then(|s| s.read(cx).agent_status().and_then(first_missing))
                        .unwrap_or(Permission::Accessibility);
                    guide(missing, cx);
                }))
        });
        rows = rows.child(row(
            status_icon(checks.accessibility, pal),
            tr!("workspaces.onboarding.accessibility_title"),
            tr!("workspaces.onboarding.accessibility_body"),
            action,
            pal,
        ));
    }
    rows = rows.child(row(
        status_icon(checks.agent, pal),
        tr!("workspaces.onboarding.agent_title"),
        tr!("workspaces.onboarding.agent_body"),
        None,
        pal,
    ));

    v_flex()
        .w_full()
        .p_4()
        .gap_3()
        .border_b_1()
        .border_color(pal.border)
        .bg(pal.panel)
        .child(
            h_flex()
                .w_full()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .text_body()
                        .text_color(pal.text_primary)
                        .child(tr!("workspaces.onboarding.title")),
                )
                .child(
                    Button::new("onboarding-dismiss")
                        .ghost()
                        .small()
                        .label(tr!("workspaces.onboarding.dismiss"))
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.onboarding_dismissed = true;
                            cx.notify();
                        })),
                ),
        )
        .child(
            div()
                .text_caption()
                .text_color(pal.text_muted)
                .child(tr!("workspaces.onboarding.intro")),
        )
        .child(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreachable_agent_is_pending_and_shows_the_card() {
        let c = checks(&AgentLink::Unreachable { retrying: false });
        assert_eq!(c.agent, Step::Pending);
        assert_eq!(c.accessibility, Step::Unknown);
        assert!(should_show(c, false));
    }

    #[test]
    fn connecting_or_reconnecting_does_not_show_the_card() {
        assert_eq!(checks(&AgentLink::Connecting).agent, Step::Unknown);
        assert!(!should_show(checks(&AgentLink::Connecting), false));
    }

    #[test]
    fn dismissal_hides_the_card_even_when_unmet() {
        let c = Checks {
            accessibility: Step::Pending,
            agent: Step::Pending,
        };
        assert!(should_show(c, false));
        assert!(!should_show(c, true));
    }

    #[test]
    fn card_hidden_when_every_requirement_is_met_or_unknown() {
        let met = Checks {
            accessibility: Step::Ready,
            agent: Step::Ready,
        };
        let unknown = Checks {
            accessibility: Step::Unknown,
            agent: Step::Unknown,
        };
        assert!(!should_show(met, false));
        assert!(!should_show(unknown, false));
    }
}
