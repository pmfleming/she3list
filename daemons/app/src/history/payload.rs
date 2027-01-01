//! A stored point as text: its fields in one JSON object, without those that say nothing.
//!
//! A point has eighty fields and most are zero for most applications. Every field has a
//! default, so what is missing reads as it was.
//!
//! The form is the daemon's own. The messages of the socket have the same figures in
//! another one, so a change there does not change what is stored.
use super::ResourceHistoryPoint;
use crate::model::{
    ComputeUsage, HistoricalResourceUsage, MetricAvailability, NetworkUsage, ResourceAvailability,
    ResourcePeaks, StorageUsage,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::sync::LazyLock;

#[derive(Serialize, Deserialize)]
struct Stored {
    timestamp_ms: u64,
    duration_ms: u64,
    #[serde(flatten)]
    usage: StoredUsage,
}

/// [`HistoricalResourceUsage`] without what is worked out for whoever asks.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct StoredUsage {
    #[serde(skip_serializing_if = "Option::is_none")]
    availability: Option<ResourceAvailability>,
    #[serde(flatten)]
    compute: ComputeUsage,
    #[serde(flatten)]
    storage: StorageUsage,
    #[serde(flatten)]
    network: NetworkUsage,
    energy_mwh: f64,
    battery_percent: f64,
    average_power_watts: f64,
    system_power_watts: f64,
    attributed_fraction: f64,
    energy_source: String,
    energy_confidence: String,
    sample_count: u64,
    coverage: f64,
    peaks: ResourcePeaks,
}

impl From<HistoricalResourceUsage> for StoredUsage {
    fn from(usage: HistoricalResourceUsage) -> Self {
        // Every field by name: a new one is either stored or left out on purpose.
        let HistoricalResourceUsage {
            metric_availability: _,
            availability,
            compute,
            storage,
            network,
            energy_mwh,
            battery_percent,
            average_power_watts,
            system_power_watts,
            attributed_fraction,
            energy_source,
            energy_confidence,
            sample_count,
            coverage,
            peaks,
        } = usage;
        Self {
            availability,
            compute,
            storage,
            network,
            energy_mwh,
            battery_percent,
            average_power_watts,
            system_power_watts,
            attributed_fraction,
            energy_source,
            energy_confidence,
            sample_count,
            coverage,
            peaks,
        }
    }
}

impl From<StoredUsage> for HistoricalResourceUsage {
    fn from(stored: StoredUsage) -> Self {
        Self {
            metric_availability: MetricAvailability::empty(),
            availability: stored.availability,
            compute: stored.compute,
            storage: stored.storage,
            network: stored.network,
            energy_mwh: stored.energy_mwh,
            battery_percent: stored.battery_percent,
            average_power_watts: stored.average_power_watts,
            system_power_watts: stored.system_power_watts,
            attributed_fraction: stored.attributed_fraction,
            energy_source: stored.energy_source,
            energy_confidence: stored.energy_confidence,
            sample_count: stored.sample_count,
            coverage: stored.coverage,
            peaks: stored.peaks,
        }
    }
}

static NOTHING: LazyLock<Value> =
    LazyLock::new(|| serde_json::to_value(StoredUsage::default()).unwrap_or_default());

pub(super) fn encode(point: &ResourceHistoryPoint) -> serde_json::Result<String> {
    let mut value = serde_json::to_value(Stored {
        timestamp_ms: point.timestamp_ms,
        duration_ms: point.duration_ms,
        usage: point.resources.clone().into(),
    })?;
    if let (Some(fields), Some(nothing)) = (value.as_object_mut(), NOTHING.as_object()) {
        shorten(fields, nothing);
    }
    Ok(value.to_string())
}

fn shorten(fields: &mut Map<String, Value>, nothing: &Map<String, Value>) {
    fields.retain(|name, value| match (value, nothing.get(name)) {
        (Value::Object(inner), Some(Value::Object(nothing))) => {
            shorten(inner, nothing);
            !inner.is_empty()
        }
        // Minus zero is equal to zero and is another text.
        (value, Some(nothing)) => {
            value != nothing || value.as_f64().is_some_and(f64::is_sign_negative)
        }
        (_, None) => true,
    });
}

pub(super) fn decode(text: &str) -> serde_json::Result<ResourceHistoryPoint> {
    let stored: Stored = serde_json::from_str(text)?;
    Ok(ResourceHistoryPoint {
        timestamp_ms: stored.timestamp_ms,
        duration_ms: stored.duration_ms,
        resources: stored.usage.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first point of `app_api::examples::history`, as the daemon wrote it when it
    /// spoke lines of JSON and stored its messages as they were.
    const STORED: &str = r#"{"attributed_fraction":0.7,"availability":{"cpu":true,"disk_space":false,"energy":false,"gpu":false,"memory":false,"network_bytes":true,"network_connections":false,"referenced_files":false,"storage":false},"average_power_watts":703.5,"battery_percent":702.5,"cancelled_write_bytes":213,"coverage":1.0,"cpu_percent":112.5,"cpu_percent_of_machine":7.0,"disk_read_bytes":201,"disk_read_bytes_per_second":203.5,"disk_space_permanent_bytes":220,"disk_space_temporary_bytes":219,"disk_space_total_bytes":218,"disk_write_bytes":202,"disk_write_bytes_per_second":204.5,"duration_ms":720,"energy_confidence":"low","energy_mwh":701.5,"energy_source":"rapl","gpu_busy_percent":33.3,"gpu_memory_allocated_bytes":18446744073709551615,"gpu_memory_bytes":109,"gpu_memory_resident_bytes":110,"gpu_percent":1e-7,"logical_read_bytes":205,"logical_read_bytes_per_second":207.5,"logical_write_bytes":206,"logical_write_bytes_per_second":208.5,"major_faults_per_second":0.1,"memory_bytes":9007199254740993,"memory_cgroup_bytes":106,"memory_private_bytes":104,"memory_pss_bytes":103,"memory_rss_bytes":102,"memory_swap_bytes":105,"network_connection_count":304,"network_receive_bytes":301,"network_receive_bytes_per_second":303.25,"network_transmit_bytes":302,"network_transmit_bytes_per_second":1e+21,"open_file_disk_bytes":214,"peaks":{"cpu_percent":706.5,"cpu_percent_of_machine":707.5,"disk_read_bytes_per_second":711.5,"disk_write_bytes_per_second":712.5,"estimated_app_power_watts":713.5,"gpu_busy_percent":710.5,"gpu_percent":709.5,"memory_bytes":708,"network_receive_bytes_per_second":714.5,"network_transmit_bytes_per_second":715.5},"process_count":107,"read_operations":209,"read_operations_per_second":211.5,"referenced_file_disk_bytes":215,"referenced_file_permanent_bytes":217,"referenced_file_temporary_bytes":216,"sample_count":705,"system_power_watts":704.5,"thread_count":108,"timestamp_ms":719,"write_operations":210,"write_operations_per_second":212.5}"#;

    #[test]
    fn what_is_stored_did_not_change_with_the_messages() {
        let mut point = app_api::examples::history().points.remove(0);
        point.resources.metric_availability = MetricAvailability::empty();
        assert_eq!(encode(&point).unwrap(), STORED);
        assert_eq!(decode(STORED).unwrap(), point);
    }

    #[test]
    fn a_point_reads_back_as_it_was_and_an_idle_one_is_short() {
        for mut point in app_api::examples::history().points {
            point.resources.metric_availability = MetricAvailability::empty();
            assert_eq!(decode(&encode(&point).unwrap()).unwrap(), point);
        }
        let idle = ResourceHistoryPoint {
            timestamp_ms: 15_000,
            duration_ms: 15_000,
            resources: HistoricalResourceUsage {
                coverage: -0.0,
                ..Default::default()
            },
        };
        let text = encode(&idle).unwrap();
        assert_eq!(
            text,
            r#"{"coverage":-0.0,"duration_ms":15000,"timestamp_ms":15000}"#
        );
        assert!(decode(&text).unwrap().resources.coverage.is_sign_negative());
    }
}
