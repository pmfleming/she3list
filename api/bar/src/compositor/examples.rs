//! Made-up values with every optional part present and hardly two numbers alike.
//!
//! Every field is written out, without `..Default::default()`: a state that gets a field has to
//! get it here too, and so goes through the tests of this crate and of the daemon.
use super::{
    CompositorSnapshot, Insets, PreferenceState, WorkAreaState,
    displays::{
        DisplayPolicy, DisplayPolicyState, DockingState, focus,
        layout::{Advanced, Alignment, Document, Identity, Layout, Relative, Setting, Side, Trial},
        output::{Hardware, Mode, Options, Output},
        profiles,
    },
    workspaces::{
        ActiveWindow, Close, CloseRecord, CloseStatus, Context, Create, Item, Lease, MonitorState,
        Placement, Purpose, Reservation, ReservationStatus, Strip, Target, WindowIdentity,
        Workspace, WorkspaceState,
    },
};
use crate::published::Published;

fn error() -> Option<String> {
    Some("Example \"é\" 🦀\n\t\\ \u{1} </x>".into())
}

pub fn snapshot() -> CompositorSnapshot {
    CompositorSnapshot {
        workspaces: Published::example(workspaces()),
        work_area: Published::example(work_area()),
        preferences: Published::example(preferences()),
        displays: Published::example(displays()),
    }
}

pub fn work_area() -> WorkAreaState {
    let insets = Insets {
        left: 1.0,
        top: 42.5,
        right: 2.0,
        bottom: 3.0,
    };
    WorkAreaState {
        available: true,
        monitors: [("eDP-1".into(), insets)].into(),
        error: error(),
    }
}

pub fn preferences() -> PreferenceState {
    PreferenceState {
        available: true,
        animations_enabled: Some(false),
        error: error(),
    }
}

pub fn workspaces() -> WorkspaceState {
    let item = Item {
        id: 7,
        label: "Example app".into(),
        icon: "workspace".into(),
        number: "7".into(),
        temporary: true,
        divider_before: true,
        active: true,
        occupied: true,
        urgent: true,
        accessible_name: "Workspace 7, Example app, 2 windows.".into(),
    };
    WorkspaceState {
        strip: Strip {
            session: "session-1".into(),
            available: true,
            monitors: [("eDP-1".into(), vec![item])].into(),
            error: error(),
        },
        available: true,
        focused_monitor: Some("eDP-1".into()),
        active_window: Some(ActiveWindow {
            address: "0x1f".into(),
            title: "Example — window".into(),
            class_name: "com.example.App".into(),
            initial_class: "example".into(),
            workspace_id: Some(7),
            workspace_address: Some("0x2f".into()),
            fullscreen: true,
            floating: true,
        }),
        monitors: vec![MonitorState {
            id: 1,
            name: "eDP-1".into(),
            focused: true,
            active_workspace_id: Some(7),
            active_workspace_address: Some("0x2f".into()),
        }],
        workspaces: vec![Workspace {
            id: Some(7),
            address: Some("0x2f".into()),
            name: "seven".into(),
            monitor: "eDP-1".into(),
            windows: 2,
            urgent: true,
            fullscreen: true,
            last_window_title: "Example — window".into(),
        }],
        error: error(),
    }
}

pub fn context() -> Context {
    Context {
        session: "session-1".into(),
        monitor: "eDP-1".into(),
        workspace_id: 2,
    }
}

pub fn create() -> Create {
    Create {
        request_id: "launch-1".into(),
        context: context(),
        purpose: Purpose::Launch,
        workspace_id: Some(7),
        origin: "Example app".into(),
        icon: "com.example.App".into(),
    }
}

pub fn lease() -> Lease {
    Lease {
        session: "session-1".into(),
        request_id: "launch-1".into(),
        workspace_id: 7,
        generation: "generation-1".into(),
    }
}

fn window() -> WindowIdentity {
    WindowIdentity {
        address: "0x1f".into(),
        pid: 4321,
        workspace_id: 2,
    }
}

pub fn placement() -> Placement {
    Placement {
        lease: lease(),
        window: window(),
        follow: true,
    }
}

pub fn reservation() -> Reservation {
    Reservation {
        request: create(),
        lease: lease(),
        writer: "writer-1".into(),
        released: true,
        placed: true,
        placement: Some(placement()),
        status: ReservationStatus::Released,
    }
}

pub fn close() -> Close {
    Close {
        request_id: "close-1".into(),
        context: context(),
    }
}

pub fn close_record() -> CloseRecord {
    CloseRecord {
        request: close(),
        targets: vec![Target {
            window: window(),
            token: "window-1".into(),
            attempted: true,
        }],
        status: CloseStatus::StillOpen,
        error: error(),
    }
}

pub fn setting() -> Setting {
    Setting {
        name: "DP-1".into(),
        mode: "3840x2160@120.00Hz".into(),
        x: 1536,
        y: -40,
        scale: 1.5,
        transform: 1,
        enabled: true,
        mirror_of: "HDMI-A-1".into(),
        identity: Some(Identity {
            make: "Example".into(),
            model: "Desk 27".into(),
            serial: "DESK-1".into(),
            description: "Example Desk 27".into(),
        }),
        relative: Some(Relative {
            reference: "eDP-1".into(),
            side: Side::Right,
            alignment: Alignment::Center,
            gap: 8,
        }),
        match_connector: true,
        advanced: advanced(),
    }
}

fn advanced() -> Advanced {
    Advanced {
        vrr: Some(true),
        bit_depth: Some(10),
        color: Some("hdr".into()),
        sdr_brightness: Some(1.2),
        sdr_saturation: Some(0.9),
    }
}

fn layout() -> Layout {
    Layout {
        outputs: vec![setting()],
    }
}

pub fn displays() -> DisplayPolicyState {
    DisplayPolicyState {
        available: true,
        baseline: "baseline-desk".into(),
        policy: DisplayPolicy {
            prefer_external: true,
        },
        status: "layout-preview".into(),
        docking_state: DockingState::Failed,
        error: error(),
        outputs: vec![Output {
            id: 1,
            name: "DP-1".into(),
            description: "Example Desk 27".into(),
            make: "Example".into(),
            model: "Desk 27".into(),
            serial: "DESK-1".into(),
            width: 3840,
            height: 2160,
            disabled: true,
            focused: true,
            scale: 1.5,
            refresh_rate: 119.88,
            x: 1537,
            y: -41,
            transform: 3,
            hardware: Hardware {
                hdr: Some(true),
                bt2020: Some(false),
                chroma: Some(true),
                vrr_capable: Some(true),
            },
            supported: true,
            internal: true,
            current_mode: "3840x2160@119.88Hz".into(),
            modes: vec![Mode {
                id: "3840x2160@119.88Hz".into(),
                width: 3840,
                height: 2160,
                rate: 119.88,
                size: "3840 × 2160".into(),
            }],
            mirror_of: "HDMI-A-1".into(),
            advanced_observed: advanced(),
            advanced_options: Options {
                vrr: vec![false, true],
                bit_depth: vec![8, 10],
                color: vec!["srgb".into(), "hdr".into()],
                sdr_brightness: true,
                sdr_saturation: true,
            },
        }],
        layout: Document {
            profiles: profiles::Catalog {
                items: vec![profiles::Profile {
                    name: "Desk".into(),
                    layout: layout(),
                    required: vec!["DP-1".into()],
                    priority: -10,
                    plugged: Some(true),
                    lid_closed: Some(false),
                }],
                automatic: true,
                active: Some("Desk".into()),
                fallback: Some("Travel".into()),
                revision: 4,
                attempted: Some("Office".into()),
                error: error(),
            },
            manual_enablement: true,
            saved: layout(),
            trial: Some(Trial {
                profile: Some("Desk".into()),
                automatic: true,
                id: "trial-desk".into(),
                expires_at: 2_147_483_647,
                proposed: layout(),
                previous: layout(),
            }),
        },
        focus: focus::State {
            available: true,
            values: [
                ("cursor:no_warps".into(), focus::Value::Switch(true)),
                ("input:follow_mouse".into(), focus::Value::Whole(2)),
            ]
            .into(),
            saved: [(
                "input:follow_mouse_threshold".into(),
                focus::Value::Fraction(1.5),
            )]
            .into(),
            error: error(),
        },
        configured_outputs: vec![setting()],
        profile_context: profiles::Context {
            plugged: Some(true),
            lid_closed: Some(false),
        },
        profile_reason: "Matched: Desk (priority -10, 1 required displays)".into(),
        profile_bindings: [("DP-1".into(), "DP-2".into())].into(),
    }
}
