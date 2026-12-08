//! Replacement programs whose non-opaque candidate walks hung NVIDIA GPUs (DXGI_ERROR_DEVICE_HUNG, #486,
//! #2925) trace every ray with all geometry opaque: no triangle candidate comes back to the program, so its
//! candidate loop does not run. A replacement made again from a translation would bring the walk back.

const FORCED_OPAQUE: [&str; 25] = [
    "08e50a381bf0a55d",
    "0f9382de73901605",
    "0fa0a1fcb90a8d21",
    "17829ac71aab4e8d",
    "306e8053bb5c7b83",
    "3592426e3e9142d8",
    "36f04a4ed0ad1d9b",
    "381ef16494cc782d",
    "3adb6fc86da11a5b",
    "3d121c93c7f9a057",
    "41d9434155880e8a",
    "6d7fe7745ab9c6d8",
    "8e5d070d8d4793ea",
    "9ac4b1d124bf5473",
    "a1b20bc47e3c9597",
    "a74a0746279f960d",
    "aeb93e0888250bd3",
    "afeea48bbb9913ad",
    "b58eb3ca6ee46427",
    "be59cd593738e557",
    "ca91c1392fd098a4",
    "d5f6125b52723fc9",
    "e8c962358d862e3f",
    "f22a76fcb967ee59",
    "f76abe011ea678b3",
];

const HELPER: &str = "uint force_opaque(uint f) { return (f & ~2u) | 1u; }";

fn source(hash: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../shaders/replace")
        .join(format!("{hash}.compute.hlsl"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

#[test]
fn listed_replacements_trace_only_opaque_geometry() {
    for hash in FORCED_OPAQUE {
        let text = source(hash);
        assert!(text.contains(HELPER), "{hash}: no force_opaque helper");
        let mut queries = 0;
        for (at, open) in text.match_indices("RayQuery<") {
            let rest = &text[at + open.len()..];
            let flags = &rest[..rest.find('>').expect("RayQuery template closes")];
            assert!(flags.contains("RAY_FLAG_FORCE_OPAQUE"), "{hash}: RayQuery<{flags}> walks non-opaque candidates");
            assert!(!flags.contains("RAY_FLAG_FORCE_NON_OPAQUE"), "{hash}: RayQuery<{flags}> forces both");
            queries += 1;
        }
        let mut traces = 0;
        for (at, open) in text.match_indices(".TraceRayInline(") {
            let rest = &text[at + open.len()..];
            let flags = rest.split(',').nth(1).expect("TraceRayInline flags").trim();
            assert!(flags.starts_with("force_opaque("), "{hash}: TraceRayInline flags {flags} not forced opaque");
            traces += 1;
        }
        assert!(queries > 0 && traces > 0, "{hash}: no ray query");
    }
}