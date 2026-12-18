use tokio::runtime::{Builder, Runtime};

// On Windows the default 2 MiB worker stack was exhausted while polling
// unity_yaml_read -> property_tree_read on live prefabs. This is reserved
// address space, not a 16 MiB allocation committed up front per worker.
const WORKER_STACK_BYTES: usize = 16 * 1024 * 1024;

pub(crate) fn build() -> std::io::Result<Runtime> {
    let stack_bytes = std::env::var("RUST_MIN_STACK")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or_default()
        .max(WORKER_STACK_BYTES);
    Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(stack_bytes)
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Threading::GetCurrentThreadStackLimits;

    #[test]
    fn unity_reads_have_worker_stack_headroom() {
        let runtime = build().unwrap();
        // block_on alone would inspect the test thread, not the worker.
        let reserved = runtime
            .block_on(runtime.spawn(async {
                let (mut low, mut high) = (0, 0);
                // SAFETY: both out parameters point to distinct writable usize values.
                unsafe { GetCurrentThreadStackLimits(&mut low, &mut high) };
                high - low
            }))
            .unwrap();
        assert!(reserved >= WORKER_STACK_BYTES, "worker stack: {reserved}");
    }
}
