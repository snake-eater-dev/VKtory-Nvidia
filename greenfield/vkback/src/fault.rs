//! Recent-op ring buffer and `VK_EXT_device_fault` reporting for `VulkanBackend`.
//! Split out of `vkback/src/lib.rs` to keep file size under policy limits.

use ash::vk;
use frame::indirect::IndirectKind;
use super::DrawCall;

/// Compact record of one draw or dispatch, kept in a fixed-size ring for `DEVICE LOST` reports.
#[derive(Clone, Copy, Default)]
struct RecentOp {
    serial: u64,
    kind: &'static str,
    pipeline: u64,
    args: [u32; 3],
    targets: u8,
}

/// Fixed-size ring of recent draws/dispatches (zero heap alloc on the hot path).
pub(crate) struct RecentOps {
    ring: [RecentOp; 32],
    next: usize,
}

impl Default for RecentOps {
    fn default() -> Self {
        Self { ring: [RecentOp::default(); 32], next: 0 }
    }
}

impl RecentOps {
    pub(crate) fn record(&mut self, serial: u64, kind: &'static str, pipeline: u64, args: [u32; 3], targets: u8) {
        let len = self.ring.len();
        self.ring[self.next % len] = RecentOp { serial, kind, pipeline, args, targets };
        self.next = self.next.wrapping_add(1);
    }
}

pub(crate) fn draw_op_info(call: &DrawCall) -> (&'static str, [u32; 3]) {
    match call {
        DrawCall::Draw { vertex_count, instance_count, start_vertex, .. } => ("draw", [*vertex_count, *instance_count, *start_vertex]),
        DrawCall::Indexed { index_count, instance_count, start_index, .. } => ("draw_indexed", [*index_count, *instance_count, *start_index]),
        DrawCall::Mesh { x, y, z } => ("draw_mesh", [*x, *y, *z]),
        DrawCall::Indirect { kind: IndirectKind::Draw, .. } => ("draw_indirect", [0, 0, 0]),
        DrawCall::Indirect { kind: IndirectKind::DrawIndexed, .. } => ("draw_indexed_indirect", [0, 0, 0]),
        DrawCall::Indirect { .. } => ("draw_mesh_indirect", [0, 0, 0]),
    }
}

pub(crate) fn dispatch_op_info(direct: Option<(u32, u32, u32)>) -> (&'static str, [u32; 3]) {
    match direct {
        Some((x, y, z)) => ("dispatch", [x, y, z]),
        None => ("dispatch_indirect", [0, 0, 0]),
    }
}

impl super::VulkanBackend {
    pub(crate) fn record_recent_op(&mut self, kind: &'static str, pipeline: u64, args: [u32; 3], targets: u8) {
        self.recent_ops.record(self.serial + 1, kind, pipeline, args, targets);
    }

    /// Queries `VK_EXT_device_fault` info on `VK_ERROR_DEVICE_LOST`.
    pub fn device_fault_report(&self) -> Option<String> {
        self.d.keep.as_ref().and_then(|m| m.device_fault_report())
    }

    pub(crate) fn log_device_fault(&self, e: vk::Result) {
        if e == vk::Result::ERROR_DEVICE_LOST {
            if let Some(fault) = self.device_fault_report() {
                eprintln!("[device_fault] {fault}");
            }
        }
    }

    /// Formats up to the last 32 recorded draws/dispatches in chronological order.
    pub fn recent_ops_report(&self) -> String {
        let cap = self.recent_ops.ring.len();
        let start = self.recent_ops.next.saturating_sub(cap);
        let mut lines = Vec::new();
        for idx in start..self.recent_ops.next {
            let op = self.recent_ops.ring[idx % cap];
            if op.kind.is_empty() {
                continue;
            }
            let shaders = self.pipelines.get(&op.pipeline).map_or_else(
                || String::from("?"),
                |p| {
                    p.shaders
                        .iter()
                        .map(|(s, i)| format!("{s}:{}", self.cfg.shaders.get(*i as usize).map_or("?", |x| x.1.as_str())))
                        .collect::<Vec<_>>()
                        .join(",")
                },
            );
            lines.push(format!(
                "  serial={} {} pipeline={:#x} args={:?} targets={} shaders=[{}]",
                op.serial, op.kind, op.pipeline, op.args, op.targets, shaders
            ));
        }
        lines.join("\n")
    }
}
