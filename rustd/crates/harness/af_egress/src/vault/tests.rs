use af_core::clock::FixedClock;
use af_core::error_code::GH_MINT_FAILED;

use super::{REFRESH_MARGIN, Vault};
use crate::error::Error;
use crate::fixture::{
    GITHUB, GRAFANA, GRAFANA_TOKEN, RUN_ID, START, TOKEN_LIFETIME, policy, shown,
};
use crate::sign_in::Lookup;
use crate::testing::CountingMint;

/// The token the mint answers.
const MINTED: &str = "ghs_minted_token";

#[tokio::test]
async fn should_resolve_static_sign_in_headers_without_minting()
-> Result<(), Box<dyn std::error::Error>> {
    let policy = policy();
    let lookup = Lookup::from_policy(&policy);
    let chosen = lookup
        .held(GRAFANA)
        .first()
        .ok_or("missing grafana sign-in")?;
    let clock = FixedClock::at(START);
    let mint = CountingMint::answering(MINTED, TOKEN_LIFETIME, clock.clone());
    let mut vault = Vault::new(RUN_ID, &mint, &clock);

    let headers = vault.sign_in_headers(chosen).await;

    let pairs: Result<Vec<(String, String)>, _> = headers
        .map(|list| {
            list.into_iter()
                .map(|(k, v)| (k, v.expose().to_owned()))
                .collect()
        })
        .map_err(|error| shown(&error));
    assert_eq!(
        pairs,
        Ok(vec![(
            "authorization".to_owned(),
            format!("Bearer {GRAFANA_TOKEN}")
        )])
    );
    assert_eq!(mint.asked(), 0);
    Ok(())
}

#[tokio::test]
async fn should_mint_once_and_reuse_until_shortly_before_expiry()
-> Result<(), Box<dyn std::error::Error>> {
    let policy = policy();
    let lookup = Lookup::from_policy(&policy);
    let chosen = lookup
        .held(GITHUB)
        .first()
        .ok_or("missing github sign-in")?;
    let clock = FixedClock::at(START);
    let mint = CountingMint::answering(MINTED, TOKEN_LIFETIME, clock.clone());
    let mut vault = Vault::new(RUN_ID, &mint, &clock);

    for _call in 0..3 {
        let headers = vault.sign_in_headers(chosen).await?;
        assert_eq!(
            headers
                .iter()
                .map(|(k, v)| (k.as_str(), v.expose()))
                .collect::<Vec<_>>(),
            vec![("authorization", format!("Bearer {MINTED}").as_str())]
        );
    }
    assert_eq!(mint.asked(), 1);

    clock.advance(TOKEN_LIFETIME.saturating_sub(REFRESH_MARGIN));
    let refilled = vault.sign_in_headers(chosen).await?;

    assert_eq!(
        refilled
            .iter()
            .map(|(k, v)| (k.as_str(), v.expose()))
            .collect::<Vec<_>>(),
        vec![("authorization", format!("Bearer {MINTED}-2").as_str())]
    );
    assert_eq!(mint.asked(), 2);
    assert_eq!(
        vault.mask(&format!("old {MINTED} new {MINTED}-2")),
        "old «secret:github.token» new «secret:github.token»",
        "the replaced token stays masked: the upstream may honour it until it expires"
    );
    Ok(())
}

#[tokio::test]
async fn should_refuse_with_the_daemons_words_when_the_mint_is_refused()
-> Result<(), Box<dyn std::error::Error>> {
    let policy = policy();
    let lookup = Lookup::from_policy(&policy);
    let chosen = lookup
        .held(GITHUB)
        .first()
        .ok_or("missing github sign-in")?;
    let clock = FixedClock::at(START);
    let mint = CountingMint::refusing("UZ-REPAIR-004: grant revoked", clock.clone());
    let mut vault = Vault::new(RUN_ID, &mint, &clock);

    let filled = vault.sign_in_headers(chosen).await;

    assert_eq!(
        filled.err().as_ref().map(shown),
        Some(shown(&Error::mint_refused(
            GH_MINT_FAILED,
            "UZ-REPAIR-004: grant revoked"
        )))
    );
    Ok(())
}

#[tokio::test]
async fn should_mask_every_minted_token_and_nothing_before_a_mint()
-> Result<(), Box<dyn std::error::Error>> {
    let policy = policy();
    let lookup = Lookup::from_policy(&policy);
    let chosen = lookup
        .held(GITHUB)
        .first()
        .ok_or("missing github sign-in")?;
    let clock = FixedClock::at(START);
    let mint = CountingMint::answering(MINTED, TOKEN_LIFETIME, clock.clone());
    let mut vault = Vault::new(RUN_ID, &mint, &clock);
    let echoed = format!("upstream echoed {MINTED}");

    assert_eq!(vault.mask(&echoed), echoed);
    let filled = vault.sign_in_headers(chosen).await?;

    assert_eq!(
        filled.first().map(|(_, value)| value.expose()),
        Some(format!("Bearer {MINTED}").as_str())
    );
    assert_eq!(vault.mask(&echoed), "upstream echoed «secret:github.token»");
    Ok(())
}
