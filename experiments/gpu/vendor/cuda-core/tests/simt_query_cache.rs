use cuda_core::CudaContext;

#[test]
fn function_lookup_belongs_to_the_loaded_image() {
    let ctx = CudaContext::new(0).unwrap();
    let load = |entry: &str, threads| {
        ctx.load_module_from_ptx_src(&format!(
            ".version 6.0\n.target sm_50\n.address_size 64\n\
             .visible .entry {entry}() {{ ret; }}\n\
             .visible .entry common() .maxntid {threads},1,1 {{ ret; }}"
        )).unwrap()
    };
    let original = load("first", 32);
    let owner = std::sync::Arc::downgrade(&original);
    original.load_function("first").unwrap();
    for _ in 0..2 {
        assert_eq!(original.load_function("common").unwrap().max_threads_per_block().unwrap(), 32);
    }
    drop(original);
    assert!(owner.upgrade().is_none());
    let reloaded = load("second", 64);
    assert_eq!(reloaded.load_function("common").unwrap().max_threads_per_block().unwrap(), 64);
    assert!(reloaded.load_function("first").is_err());
    reloaded.load_function("second").unwrap();
}

#[test]
fn stream_ids_do_not_alias() {
    let ctx = CudaContext::new(0).unwrap();
    let first = ctx.new_stream().unwrap();
    let second = ctx.new_stream().unwrap();
    let first_id = first.id().unwrap();
    assert_ne!(first_id, second.id().unwrap());
    assert_eq!(first.id().unwrap(), first_id);
    drop(first);
    assert_ne!(ctx.new_stream().unwrap().id().unwrap(), first_id);
}
