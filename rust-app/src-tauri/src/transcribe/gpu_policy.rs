//! Выбор GPU-бэкенда: Metal не требует Windows-библиотек cuBLAS.

pub fn available(cuda: bool, metal: bool, cuda_loaded: bool, blocked: bool) -> bool {
    (metal || (cuda && cuda_loaded)) && !blocked
}

pub fn prefer_cpu_for_auto(nvidia: bool, metal: bool) -> bool {
    !nvidia && !metal
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_keeps_metal_without_nvidia() {
        assert!(!prefer_cpu_for_auto(false, true));
        assert!(prefer_cpu_for_auto(false, false));
        assert!(!prefer_cpu_for_auto(true, false));
    }

    #[test]
    fn metal_does_not_require_cuda_runtime() {
        assert!(available(false, true, false, false));
    }

    #[test]
    fn cuda_requires_loaded_runtime() {
        assert!(!available(true, false, false, false));
        assert!(available(true, false, true, false));
    }

    #[test]
    fn crash_block_disables_both_backends() {
        assert!(!available(true, false, true, true));
        assert!(!available(false, true, false, true));
    }

    #[test]
    fn cpu_build_has_no_gpu() {
        assert!(!available(false, false, true, false));
    }
}
