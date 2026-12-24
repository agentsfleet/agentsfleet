use af_observability::metrics::registry::Registry;

use super::BootFailure;

/// Both telemetry variants report the same boot stage.
#[test]
fn a_refused_metric_contract_reports_the_telemetry_phase() -> Result<(), &'static str> {
    let refused = Registry::read("name\tkind\na.family\tcounter\n")
        .err()
        .ok_or("a row short of the declared columns does not read clean")?;

    let failure = BootFailure::from(refused);
    assert_eq!(
        failure.phase(),
        "telemetry",
        "a refused registry reports under telemetry"
    );
    assert!(
        !failure.to_string().is_empty(),
        "and renders a sentence a boot log can carry"
    );
    Ok(())
}

/// A census refusal raised inside the transport's install reports as the
/// census's own variant, as it did before the transport moved crates;
/// any other transport failure stays the exporter's.
#[tokio::test]
async fn a_ceiling_refused_at_install_is_still_a_census_refusal() -> Result<(), &'static str> {
    let config = af_otlp::OtlpConfig::new("http://127.0.0.1:1", af_otlp::OTEL_ENDPOINT_KNOB)
        .map_err(|_refused| "url")?;
    let zero = Registry::read(ZERO_CEILING).map_err(|_refused| "zero")?;
    let refused = af_otlp::Builder::new(&config, af_otlp::Service::new("a-test", "0.0.0"), zero)
        .install()
        .err()
        .ok_or("zero ceiling")?;
    assert!(matches!(
        BootFailure::from(refused),
        BootFailure::Contract(_)
    ));

    let exporter = BootFailure::from(af_otlp::Error::from(af_otlp::Refused {
        knob: af_otlp::OTEL_ENDPOINT_KNOB,
        why: "a sentence",
    }));
    assert!(matches!(exporter, BootFailure::Exporter(_)));
    assert!(std::error::Error::source(&exporter).is_some());
    let db = afd_db::test_util::unreachable_db();
    let err = afd_admin::PlatformKeys::new(db)
        .list()
        .await
        .err()
        .ok_or("db")?;
    assert_eq!(
        BootFailure::SystemWorkspaceDefaults(err).phase(),
        "system_workspace"
    );
    assert_eq!(
        BootFailure::Identity(afd_auth::verifier::VerifyError::KeySetUnavailable).phase(),
        "identity"
    );
    Ok(())
}

const ZERO_CEILING: &str = "name\tkind\tnumber\tunit\ttemporality\tlabels\tbounds\tpolicy\tlive_read\tcategory\twatch_for\n\
                            a.family\tcounter\tu64\t1\tcumulative\t-\t-\tfixed:0\tno\ttraffic\tnothing\n";
