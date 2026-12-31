//! The messages of the socket are types of `app-api`. Here is what only the daemon
//! does with them: how a measurement becomes one.
use crate::metrics::{rate, rounded};
pub use app_api::{model::*, projection::MetricAvailability};

pub(crate) trait NormalizeCpu {
    fn normalize_cpu(&mut self, logical_cpus: usize);
}

impl NormalizeCpu for ComputeUsage {
    fn normalize_cpu(&mut self, logical_cpus: usize) {
        let raw_cpu = self.cpu_percent.max(0.0);
        self.cpu_percent = rounded(raw_cpu, 1);
        self.cpu_percent_of_machine =
            rounded((raw_cpu / logical_cpus.max(1) as f64).clamp(0.0, 100.0), 1);
        self.gpu_percent = rounded(self.gpu_percent, 1);
        self.gpu_busy_percent = rounded(self.gpu_busy_percent.clamp(0.0, 100.0), 1);
    }
}

pub(crate) trait WithRates {
    fn with_rates(self, seconds: f64) -> Self;
}

impl WithRates for StorageUsage {
    fn with_rates(mut self, seconds: f64) -> Self {
        self.disk_read_bytes_per_second = rate(self.disk_read_bytes as f64, seconds, 1);
        self.disk_write_bytes_per_second = rate(self.disk_write_bytes as f64, seconds, 1);
        self.logical_read_bytes_per_second = rate(self.logical_read_bytes as f64, seconds, 1);
        self.logical_write_bytes_per_second = rate(self.logical_write_bytes as f64, seconds, 1);
        self.read_operations_per_second = rate(self.read_operations as f64, seconds, 1);
        self.write_operations_per_second = rate(self.write_operations as f64, seconds, 1);
        self
    }
}

impl WithRates for NetworkUsage {
    fn with_rates(mut self, seconds: f64) -> Self {
        self.network_receive_bytes_per_second = rate(self.network_receive_bytes as f64, seconds, 1);
        self.network_transmit_bytes_per_second =
            rate(self.network_transmit_bytes as f64, seconds, 1);
        self
    }
}

pub(crate) trait Acquisition {
    fn unprojected() -> Self;
    fn with_availability(self) -> Self;
}

impl Acquisition for ResourceUsage {
    /// Acquisition starts without a response projection. Unlike public Default,
    /// this constructor does not allocate the unavailable-metric map.
    fn unprojected() -> Self {
        Self {
            metric_availability: MetricAvailability::empty(),
            compute: ComputeUsage::default(),
            storage: StorageUsage::default(),
            network: NetworkUsage::default(),
            energy: EnergyUsage::default(),
            measurement: ResourceMeasurement::default(),
        }
    }

    /// Project only after acquisition metadata and target-specific storage are final.
    fn with_availability(mut self) -> Self {
        self.metric_availability = ResourceAvailability::for_usage(&self).project();
        self
    }
}

pub(crate) trait Peaks {
    fn for_usage(usage: &ResourceUsage) -> Self;
    fn merge(&mut self, other: &Self);
}

impl Peaks for ResourcePeaks {
    fn for_usage(usage: &ResourceUsage) -> Self {
        Self {
            cpu_percent: usage.compute.cpu_percent,
            cpu_percent_of_machine: usage.compute.cpu_percent_of_machine,
            memory_bytes: usage.compute.memory_bytes,
            gpu_percent: usage.compute.gpu_percent,
            gpu_busy_percent: usage.compute.gpu_busy_percent,
            disk_read_bytes_per_second: usage.storage.disk_read_bytes_per_second,
            disk_write_bytes_per_second: usage.storage.disk_write_bytes_per_second,
            network_receive_bytes_per_second: usage.network.network_receive_bytes_per_second,
            network_transmit_bytes_per_second: usage.network.network_transmit_bytes_per_second,
            estimated_app_power_watts: usage.energy.estimated_app_power_watts,
        }
    }

    fn merge(&mut self, other: &Self) {
        self.memory_bytes = self.memory_bytes.max(other.memory_bytes);
        for (peak, value) in [
            (&mut self.cpu_percent, other.cpu_percent),
            (
                &mut self.cpu_percent_of_machine,
                other.cpu_percent_of_machine,
            ),
            (&mut self.gpu_percent, other.gpu_percent),
            (&mut self.gpu_busy_percent, other.gpu_busy_percent),
            (
                &mut self.disk_read_bytes_per_second,
                other.disk_read_bytes_per_second,
            ),
            (
                &mut self.disk_write_bytes_per_second,
                other.disk_write_bytes_per_second,
            ),
            (
                &mut self.network_receive_bytes_per_second,
                other.network_receive_bytes_per_second,
            ),
            (
                &mut self.network_transmit_bytes_per_second,
                other.network_transmit_bytes_per_second,
            ),
            (
                &mut self.estimated_app_power_watts,
                other.estimated_app_power_watts,
            ),
        ] {
            *peak = peak.max(value);
        }
    }
}

pub(crate) trait Observed {
    fn for_usage(usage: &ResourceUsage) -> Self;
    fn intersect(&mut self, other: &Self);
}

impl Observed for ResourceAvailability {
    fn for_usage(usage: &ResourceUsage) -> Self {
        let measurement = &usage.measurement;
        Self {
            cpu: measurement.coverage > 0.0,
            memory: matches!(measurement.memory_source.as_str(), "pss" | "rss-fallback"),
            gpu: measurement.gpu_available,
            storage: measurement.storage_available,
            referenced_files: measurement.referenced_files_available,
            disk_space: measurement.disk_space_scope == "identified-app-directories",
            network_bytes: measurement.network_bytes_available,
            network_connections: measurement.network_connections_available,
            energy: usage.energy.energy_source == "rapl",
        }
    }

    fn intersect(&mut self, other: &Self) {
        self.cpu &= other.cpu;
        self.memory &= other.memory;
        self.gpu &= other.gpu;
        self.storage &= other.storage;
        self.referenced_files &= other.referenced_files;
        self.disk_space &= other.disk_space;
        self.network_bytes &= other.network_bytes;
        self.network_connections &= other.network_connections;
        self.energy &= other.energy;
    }
}
