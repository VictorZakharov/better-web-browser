//! What makes a description unusable, whichever connection it is for.

use super::*;

pub(super) fn is_allowed(side: Side, kind: Kind, signaling: Signaling) -> bool {
    use Signaling::{
        HaveLocalOffer, HaveLocalProvisional, HaveRemoteOffer, HaveRemoteProvisional, Stable,
    };
    match (side, kind) {
        (Side::Local, Kind::Offer) => matches!(signaling, Stable | HaveLocalOffer),
        (Side::Local, _) => matches!(signaling, HaveRemoteOffer | HaveLocalProvisional),
        (Side::Remote, Kind::Offer) => matches!(signaling, Stable | HaveRemoteOffer),
        (Side::Remote, _) => matches!(signaling, HaveLocalOffer | HaveRemoteProvisional),
    }
}

pub(super) fn check_answer(
    kind: Kind,
    answer: &Description,
    offer: &Description,
) -> std::result::Result<(), &'static str> {
    let same =
        |(ours, theirs): (&Section, &Section)| ours.mid == theirs.mid && ours.kind == theirs.kind;
    if offer.sections.len() != answer.sections.len()
        || !offer.sections.iter().zip(&answer.sections).all(same)
    {
        return Err("the answer's sections differ from the offer's");
    }
    let either = answer
        .sections
        .iter()
        .any(|section| section.transport.setup == Some(Setup::Either));
    if kind == Kind::Answer && either {
        return Err("an answer has to settle a=setup");
    }
    Ok(())
}

/// What every section that is not refused needs.
pub(super) fn check_connected(
    kind: Kind,
    description: &Description,
    connected: &[&Section],
) -> std::result::Result<(), &'static str> {
    if connected.iter().any(|section| {
        section.transport.ice_user.is_empty() || section.transport.ice_password.is_empty()
    }) {
        return Err("a section has no a=ice-ufrag or a=ice-pwd");
    }
    if connected
        .iter()
        .any(|section| section.transport.fingerprint.is_empty())
    {
        return Err("a section has no a=fingerprint");
    }
    if kind != Kind::Offer && connected.len() > 1 {
        // Breeze offers to bundle everything and refuses what an offer leaves outside.
        let separate = connected
            .iter()
            .any(|section| !description.bundle.contains(&section.mid));
        if separate {
            return Err("the answer does not bundle every section");
        }
    }
    Ok(())
}
