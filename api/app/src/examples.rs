//! Made-up values with every optional part present and no two numbers alike.
use crate::{
    PERSISTENCE_HISTORY,
    kept::{HistoryQuestion, Kept, Unreadable},
    model::*,
    params::{ApplicationAction, HistoryCursor},
    persistence::Persistence,
    projection::MetricAvailability,
    software::*,
};

fn compute() -> ComputeUsage {
    ComputeUsage {
        cpu_percent: 112.5,
        cpu_percent_of_machine: 7.0,
        memory_bytes: 9_007_199_254_740_993,
        memory_rss_bytes: 102,
        memory_pss_bytes: 103,
        memory_private_bytes: 104,
        memory_swap_bytes: 105,
        memory_cgroup_bytes: 106,
        process_count: 107,
        thread_count: 108,
        major_faults_per_second: 0.1,
        gpu_percent: 1e-7,
        gpu_busy_percent: 33.3,
        gpu_memory_bytes: 109,
        gpu_memory_resident_bytes: 110,
        gpu_memory_allocated_bytes: u64::MAX,
    }
}

fn storage() -> StorageUsage {
    StorageUsage {
        disk_read_bytes: 201,
        disk_write_bytes: 202,
        disk_read_bytes_per_second: 203.5,
        disk_write_bytes_per_second: 204.5,
        logical_read_bytes: 205,
        logical_write_bytes: 206,
        logical_read_bytes_per_second: 207.5,
        logical_write_bytes_per_second: 208.5,
        read_operations: 209,
        write_operations: 210,
        read_operations_per_second: 211.5,
        write_operations_per_second: 212.5,
        cancelled_write_bytes: 213,
        open_file_disk_bytes: 214,
        referenced_file_disk_bytes: 215,
        referenced_file_temporary_bytes: 216,
        referenced_file_permanent_bytes: 217,
        disk_space_total_bytes: 218,
        disk_space_temporary_bytes: 219,
        disk_space_permanent_bytes: 220,
    }
}

fn network() -> NetworkUsage {
    NetworkUsage {
        network_receive_bytes: 301,
        network_transmit_bytes: 302,
        network_receive_bytes_per_second: 303.25,
        network_transmit_bytes_per_second: 1e21,
        network_connection_count: 304,
    }
}

fn usage() -> ResourceUsage {
    ResourceUsage {
        metric_availability: MetricAvailability::default(),
        compute: compute(),
        storage: storage(),
        network: network(),
        energy: EnergyUsage {
            energy_mwh: 401.5,
            battery_percent: 402.5,
            power_watts: 403.5,
            estimated_app_power_watts: 404.5,
            system_power_watts: 405.5,
            battery_percent_per_hour: 406.5,
            attributed_fraction: 0.4,
            energy_source: "rapl".into(),
            energy_confidence: "low".into(),
        },
        measurement: ResourceMeasurement {
            sample_interval_ms: 501,
            attribution_method: "cgroup".into(),
            coverage: 0.5,
            memory_source: "pss".into(),
            gpu_available: true,
            storage_available: true,
            referenced_files_available: false,
            disk_space_scope: "identified-app-directories".into(),
            network_available: true,
            network_bytes_available: false,
            network_connections_available: true,
            resources_shared: true,
        },
    }
}

fn release() -> Release {
    Release {
        version: Some("2.0".into()),
        source: "vendor".into(),
        checked_at: Some(601),
        attempted_at: Some(602),
        stale: true,
        error: Some("offline".into()),
    }
}

fn record() -> Record {
    Record {
        id: "org.example.Alpha.desktop".into(),
        name: "Alpha \"é\"".into(),
        icon: "alpha".into(),
        kind: "desktop-application".into(),
        category: "code".into(),
        installations: vec![
            Installation {
                stale: true,
                scope: "system".into(),
                package_name: "alpha".into(),
                store_path: Some("/nix/store/example-alpha".into()),
                declared_version: Some("1.0".into()),
                active_version: Some("1.1".into()),
                version_origin: "active-profile".into(),
                release: Some(release()),
                update_route: Some(UpdateRoute::SelfUpdater),
                release_state: Some(ReleaseState::NotChecked),
                channel: Some("stable".into()),
            },
            Installation {
                stale: false,
                scope: "user".into(),
                package_name: "alpha".into(),
                store_path: None,
                declared_version: None,
                active_version: None,
                version_origin: "generation".into(),
                release: None,
                update_route: None,
                release_state: None,
                channel: None,
            },
        ],
    }
}

pub fn snapshot() -> Snapshot {
    Snapshot {
        revision: 11,
        observed_at: 12,
        inventory_available: true,
        inventory_total: 13,
        inventory_included: 14,
        error: Some("partial".into()),
        entries: vec![record()],
    }
}

pub fn page() -> ApplicationPage {
    ApplicationPage {
        revision: 21,
        generation: 22,
        has_more: true,
        hyprland_available: true,
        applications: vec![ApplicationSummary {
            software: Some(record()),
            identity: ApplicationIdentity {
                id: "org.example.Alpha.desktop".into(),
                kind: "desktop-application".into(),
                name: "Alpha".into(),
                generic_name: "Editor".into(),
                comment: "Edits".into(),
                icon: "alpha".into(),
                keywords: vec!["z".into(), "a".into()],
                categories: vec!["Development".into()],
                category: "code".into(),
                default_workspace_id: Some("3".into()),
                new_workspace: true,
                autostart: None,
                startup_class: "alpha".into(),
            },
            revision: 23,
            runtime: ApplicationRuntime {
                running: true,
                focused: true,
                running_count: 1,
                resources: usage(),
                instances: vec![WindowSummary {
                    id: "window-1".into(),
                    title: "One".into(),
                    class: "alpha".into(),
                    workspace_id: "3".into(),
                    workspace_name: "three".into(),
                    focused: true,
                    focus_rank: -1,
                    resources: usage(),
                }],
            },
            desktop_actions: vec![DesktopActionSummary {
                id: "new".into(),
                name: "New".into(),
                icon: "add".into(),
            }],
            match_score: 24,
            match_kind: "exact-name".into(),
            runtime_score: 25,
            score: 49,
        }],
    }
}

pub fn history() -> ApplicationResourceHistory {
    let availability = ResourceAvailability {
        cpu: true,
        network_bytes: true,
        ..Default::default()
    };
    let bucket = HistoricalResourceUsage {
        metric_availability: MetricAvailability::default(),
        availability: Some(availability),
        compute: compute(),
        storage: storage(),
        network: network(),
        energy_mwh: 701.5,
        battery_percent: 702.5,
        average_power_watts: 703.5,
        system_power_watts: 704.5,
        attributed_fraction: 0.7,
        energy_source: "rapl".into(),
        energy_confidence: "low".into(),
        sample_count: 705,
        coverage: 1.0,
        peaks: ResourcePeaks {
            cpu_percent: 706.5,
            cpu_percent_of_machine: 707.5,
            memory_bytes: 708,
            gpu_percent: 709.5,
            gpu_busy_percent: 710.5,
            disk_read_bytes_per_second: 711.5,
            disk_write_bytes_per_second: 712.5,
            estimated_app_power_watts: 713.5,
            network_receive_bytes_per_second: 714.5,
            network_transmit_bytes_per_second: 715.5,
        },
    };
    ApplicationResourceHistory {
        target_id: "org.example.Alpha.desktop".into(),
        summary: HistorySummary {
            energy_confidence: "low".into(),
            window_start_ms: 716,
            window_end_ms: 717,
            revision: "revision".into(),
            weighting: "observed-duration".into(),
            metrics: [("cpu_percent", 1.5), ("average_power_watts", 2.5)]
                .map(|(name, mean)| {
                    let summary = MetricSummary {
                        observed_total: Some(mean * 2.0),
                        total_unit: Some("mWh".into()),
                        available: true,
                        mean: Some(mean),
                        peak: Some(mean * 3.0),
                        observed_ms: 718,
                        coverage: 0.25,
                    };
                    (name.to_owned(), summary)
                })
                .into(),
        },
        points: vec![
            ResourceHistoryPoint {
                timestamp_ms: 719,
                duration_ms: 720,
                resources: bucket,
            },
            // A bucket as an older version stored it: no availability at all.
            ResourceHistoryPoint {
                timestamp_ms: 721,
                duration_ms: 722,
                resources: HistoricalResourceUsage::default(),
            },
        ],
        has_more: true,
        next_cursor: Some(cursor()),
    }
}

pub fn energy() -> ApplicationEnergyOverview {
    ApplicationEnergyOverview {
        total_energy_label: "1.3 Wh".into(),
        since_ms: 801,
        until_ms: 802,
        total_energy_mwh: 1300.5,
        energy_source: "rapl".into(),
        energy_confidence: "low".into(),
        applications: vec![ApplicationEnergySummary {
            energy_label: "1.3 Wh".into(),
            target_id: "org.example.Alpha.desktop".into(),
            name: "Alpha".into(),
            icon: "alpha".into(),
            energy_mwh: 1300.5,
            share: 1.0,
        }],
    }
}

pub fn cursor() -> HistoryCursor {
    HistoryCursor {
        target_id: "org.example.Alpha.desktop".into(),
        after_ms: 721,
        epoch: "epoch".into(),
    }
}

pub fn operation(status: OperationStatus) -> OperationResult {
    OperationResult {
        revision: 3,
        close: Some(CloseObservation {
            targeted_window_ids: vec!["window-2".into(), "window-1".into()],
            dispatched_window_ids: vec!["window-1".into()],
            remaining_window_ids: vec![],
            status: CloseStatus::Observing,
            dispatch_error: Some("refused".into()),
        }),
        id: "operation-9".into(),
        action: ApplicationAction::Launch,
        target_id: "org.example.Alpha.desktop".into(),
        status,
        message: "Launched Alpha".into(),
        launch_backend: Some("uwsm-app".into()),
        launch_scope: Some("app-graphical.slice".into()),
        placement: Some(WorkspacePlacement {
            workspace_id: "3".into(),
            status: PlacementStatus::Unavailable,
            reason: Some("ambiguous".into()),
        }),
    }
}

pub fn settings() -> Settings {
    Settings {
        target_id: "org.example.Alpha.desktop".into(),
        category: "code".into(),
        workspace_id: None,
        new_workspace: true,
        autostart: None,
    }
}

/// The preferences are damaged, and there is nothing to say of the history.
pub fn preferences_broken() -> Kept {
    Kept {
        databases: Persistence::example(),
        history: None,
    }
}

/// The engine fails on the history, and the person has chosen to wait.
pub fn history_unreadable() -> Kept {
    Kept {
        databases: Persistence::example_with_part(PERSISTENCE_HISTORY),
        history: Some(HistoryQuestion {
            since_ms: 1_767_052_800_000,
            why: Unreadable::Unclear,
            last_write_ms: 1_767_052_700_000,
            until_ms: 1_767_657_500_000,
            log_deleted: true,
            waits_since_ms: Some(1_767_056_400_000),
        }),
    }
}
