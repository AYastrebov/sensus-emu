fn main() {
    #[cfg(feature = "panel")]
    slint_build::compile_with_config("ui/panel.slint", slint_build::CompilerConfiguration::new().with_style("fluent-dark".into())).unwrap();
}
