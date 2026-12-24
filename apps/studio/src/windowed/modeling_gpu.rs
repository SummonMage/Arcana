use std::{io, sync::OnceLock};
use wgpu::{Adapter, AdapterInfo, DeviceType};

pub(super) const GIB: u64 = 1 << 30;
const HEADROOM: u64 = 2 * GIB;

pub(super) fn job_vram_bytes(selected: &AdapterInfo, requested: u64) -> u64 {
    if !cfg!(target_os = "linux") || selected.vendor != 0x1002 {
        return requested;
    }
    let pci = &selected.device_pci_bus_id;
    if pci.len() != 12
        || !pci
            .bytes()
            .all(|c| c.is_ascii_hexdigit() || matches!(c, b':' | b'.'))
    {
        return requested;
    }
    // AMDGPU reports whole-device usage, including the compositor. Sampling
    // here leaves room for growth but cannot reserve memory against other apps.
    let path = std::path::Path::new("/sys/bus/pci/devices").join(pci);
    let read = |name| {
        std::fs::read_to_string(path.join(name))
            .ok()?
            .trim()
            .parse()
            .ok()
    };
    match (read("mem_info_vram_total"), read("mem_info_vram_used")) {
        (Some(total), Some(used)) => fit_job_vram(requested, total, used),
        _ => requested,
    }
}

fn fit_job_vram(requested: u64, total: u64, used: u64) -> u64 {
    requested.min(total.saturating_sub(used).saturating_sub(HEADROOM))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum BudgetLimit {
    #[default]
    Unknown,
    TooSmall,
    Available(u32),
}

impl BudgetLimit {
    pub(super) fn from_vram_bytes(total: Option<u64>) -> Self {
        match total {
            None | Some(0) => Self::Unknown,
            Some(total) => match total.saturating_sub(HEADROOM) / GIB {
                0 => Self::TooSmall,
                // Even the largest u64 byte count represents fewer than u32::MAX GiB.
                gib => Self::Available(gib as u32),
            },
        }
    }

    pub(super) fn max_gib(self) -> u32 {
        match self {
            Self::Available(gib) => gib,
            _ => 0,
        }
    }

    pub(super) fn unavailable_reason(self) -> Option<&'static str> {
        match self {
            Self::Unknown => Some("Could not determine dedicated VRAM for the Vulkan compute GPU."),
            Self::TooSmall => Some("At least 3 GB of VRAM is needed to reserve 2 GB for the GPU."),
            Self::Available(_) => None,
        }
    }

    pub(super) fn verify(self, gib: u32) -> io::Result<()> {
        if gib <= self.max_gib() {
            return Ok(());
        }
        let reason = self.unavailable_reason().map_or_else(
            || {
                format!(
                    "The selected Vulkan compute GPU permits at most {} GB.",
                    self.max_gib()
                )
            },
            str::to_owned,
        );
        Err(io::Error::other(format!(
            "TRELLIS.2 cannot use a {gib} GB budget. {reason} Select a smaller budget or CPU only."
        )))
    }
}

pub(super) fn detected_limit() -> BudgetLimit {
    static LIMIT: OnceLock<BudgetLimit> = OnceLock::new();
    *LIMIT.get_or_init(|| {
        // TRELLIS sorts and filters these in the same order as Vulkan::open(None, false).
        trellis2::gpu::enumerate()
            .into_iter()
            .find(|info| info.device_type != DeviceType::Cpu)
            .map_or(BudgetLimit::Unknown, |info| limit_for_adapter(&info))
    })
}

pub(super) fn limit_for_adapter(selected: &AdapterInfo) -> BudgetLimit {
    // Vulkan DEVICE_LOCAL heaps on unified-memory devices can be system RAM, not VRAM.
    if selected.device_type != DeviceType::DiscreteGpu {
        return BudgetLimit::Unknown;
    }

    // TRELLIS exposes the selected adapter's info but not its raw adapter. Match its
    // complete identity (including PCI bus ID when available) to query its memory heaps.
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapters = bevy::tasks::block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN));
    BudgetLimit::from_vram_bytes(unambiguous_vram(
        adapters
            .iter()
            .filter(|adapter| adapter.get_info() == *selected)
            .map(device_local_bytes),
    ))
}

fn unambiguous_vram(mut matches: impl Iterator<Item = Option<u64>>) -> Option<u64> {
    // Identical cards with no PCI identity may have different capacities. Never guess.
    let total = matches.next()??;
    matches
        .all(|candidate| candidate == Some(total))
        .then_some(total)
}

fn device_local_bytes(adapter: &Adapter) -> Option<u64> {
    // SAFETY: The HAL guard keeps the adapter and its instance alive; this Vulkan
    // query reads properties without mutating or taking ownership of either handle.
    let properties = unsafe {
        let adapter = adapter.as_hal::<wgpu::hal::api::Vulkan>()?;
        adapter
            .shared_instance()
            .raw_instance()
            .get_physical_device_memory_properties(adapter.raw_physical_device())
    };
    // Sum heaps, not memory types: multiple memory types may refer to the same heap.
    Some(
        properties.memory_heaps[..properties.memory_heap_count as usize]
            .iter()
            .filter(|heap| heap.flags.contains(ash::vk::MemoryHeapFlags::DEVICE_LOCAL))
            .map(|heap| heap.size)
            .fold(0, u64::saturating_add),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn job_budget_reserves_room_beyond_current_desktop_usage() {
        assert_eq!(fit_job_vram(16 * GIB, 20 * GIB, 4 * GIB), 14 * GIB);
        assert_eq!(fit_job_vram(8 * GIB, 20 * GIB, 4 * GIB), 8 * GIB);
        assert_eq!(fit_job_vram(16 * GIB, 20 * GIB, 19 * GIB), 0);
        assert_eq!(fit_job_vram(16 * GIB, 20 * GIB, 21 * GIB), 0);
    }

    #[test]
    fn cap_reserves_two_gib_and_rounds_down_to_whole_gib() {
        for (bytes, max) in [
            (8 * GIB, 6),
            (24 * GIB - 1, 21),
            (24 * GIB, 22),
            (48 * GIB, 46),
        ] {
            let limit = BudgetLimit::from_vram_bytes(Some(bytes));
            assert_eq!(limit.max_gib(), max);
            assert_eq!(limit.unavailable_reason(), None);
            assert!(limit.verify(max).is_ok());
            assert!(limit.verify(max + 1).is_err());
        }
    }

    #[test]
    fn unknown_or_small_gpu_allows_cpu_only() {
        for total in [None, Some(0), Some(GIB), Some(2 * GIB), Some(3 * GIB - 1)] {
            let limit = BudgetLimit::from_vram_bytes(total);
            assert_eq!(limit.max_gib(), 0);
            assert!(limit.unavailable_reason().is_some());
            assert!(limit.verify(0).is_ok());
            assert!(limit.verify(1).is_err());
        }
        assert_eq!(BudgetLimit::from_vram_bytes(Some(3 * GIB)).max_gib(), 1);
    }

    #[test]
    fn ambiguous_adapter_matches_do_not_guess_capacity() {
        assert_eq!(unambiguous_vram([].into_iter()), None);
        assert_eq!(unambiguous_vram([Some(8 * GIB)].into_iter()), Some(8 * GIB));
        assert_eq!(
            unambiguous_vram([Some(8 * GIB); 2].into_iter()),
            Some(8 * GIB)
        );
        assert_eq!(
            unambiguous_vram([Some(8 * GIB), Some(16 * GIB)].into_iter()),
            None
        );
        assert_eq!(unambiguous_vram([Some(8 * GIB), None].into_iter()), None);
    }
}
