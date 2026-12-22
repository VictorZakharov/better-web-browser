//! Operation numbers shared with the JavaScript bindings, which embed the same
//! `operations.json` table at build time.
macro_rules! operations {
    ($($constant:ident = $value:literal, $name:literal;)*) => {
        $(pub(crate) const $constant: u32 = $value;)*
        #[cfg(test)]
        const ALL: &[(&str, u32)] = &[$(($name, $value)),*];
    };
}

operations! {
    USE_PASS = 0, "usePass";
    BEGIN_RENDER_PASS = 1, "beginRenderPass";
    BEGIN_COMPUTE_PASS = 2, "beginComputePass";
    END = 3, "end";
    COPY_BUFFER_TO_BUFFER = 10, "copyBufferToBuffer";
    COPY_BUFFER_TO_TEXTURE = 11, "copyBufferToTexture";
    COPY_TEXTURE_TO_BUFFER = 12, "copyTextureToBuffer";
    COPY_TEXTURE_TO_TEXTURE = 13, "copyTextureToTexture";
    CLEAR_BUFFER = 14, "clearBuffer";
    RESOLVE_QUERY_SET = 15, "resolveQuerySet";
    PUSH_DEBUG_GROUP = 20, "pushDebugGroup";
    POP_DEBUG_GROUP = 21, "popDebugGroup";
    INSERT_DEBUG_MARKER = 22, "insertDebugMarker";
    SET_BIND_GROUP = 30, "setBindGroup";
    SET_IMMEDIATES = 31, "setImmediates";
    SET_PIPELINE = 32, "setPipeline";
    DISPATCH_WORKGROUPS = 40, "dispatchWorkgroups";
    DISPATCH_WORKGROUPS_INDIRECT = 41, "dispatchWorkgroupsIndirect";
    SET_INDEX_BUFFER = 50, "setIndexBuffer";
    SET_VERTEX_BUFFER = 51, "setVertexBuffer";
    DRAW = 52, "draw";
    DRAW_INDEXED = 53, "drawIndexed";
    DRAW_INDIRECT = 54, "drawIndirect";
    DRAW_INDEXED_INDIRECT = 55, "drawIndexedIndirect";
    SET_VIEWPORT = 60, "setViewport";
    SET_SCISSOR_RECT = 61, "setScissorRect";
    SET_BLEND_CONSTANT = 62, "setBlendConstant";
    SET_STENCIL_REFERENCE = 63, "setStencilReference";
    BEGIN_OCCLUSION_QUERY = 64, "beginOcclusionQuery";
    END_OCCLUSION_QUERY = 65, "endOcclusionQuery";
    EXECUTE_BUNDLES = 66, "executeBundles";
}

#[test]
fn the_shared_table_matches_the_native_operations() {
    let table: std::collections::BTreeMap<String, u32> =
        serde_json::from_str(include_str!("operations.json")).unwrap();
    let native = ALL
        .iter()
        .map(|(name, value)| ((*name).to_owned(), *value))
        .collect();
    assert_eq!(table, native);
}
