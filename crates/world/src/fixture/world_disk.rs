use crate::disk::Limits;
use crate::ids::MachineId;
use crate::model::DiskReading;
use crate::world::World;

pub fn limit(w: &mut World, machine: &str, gb: u64) {
    w.disk_limits
        .insert(MachineId::new(machine), Limits::new(gb, None));
}

pub fn free(w: &mut World, machine: &str, bytes: u64) {
    w.disk_free.insert(
        MachineId::new(machine),
        DiskReading {
            free_bytes: bytes,
            read_ms: 0,
        },
    );
}
