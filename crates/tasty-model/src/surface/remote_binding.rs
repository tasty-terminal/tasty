pub use tasty_type_attach::TargetKey as RemoteBinding;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_binding_survives_a_json_roundtrip() {
        let binding = RemoteBinding {
            profile: "host".into(),
            remote_workspace: 7,
        };
        let json = serde_json::to_string(&binding).unwrap();
        assert_eq!(
            serde_json::from_str::<RemoteBinding>(&json).unwrap(),
            binding
        );
    }
}
