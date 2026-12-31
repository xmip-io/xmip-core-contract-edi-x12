#![forbid(unsafe_code)]
// A Party's bytes are read here: every offset, length and index is checked
// and refused when it does not fit, never wrapped or a panic; the tests'
// own made-up bytes are left to them.
#![cfg_attr(
    not(test),
    warn(clippy::arithmetic_side_effects, clippy::indexing_slicing)
)]

//! The ASC X12 content contract — a technology of `xmip-core-contract`.
//!
//! Two claims, decided 2026-09-07 (ADR-0042): **well-formedness is a given**
//! and **conformance is a given once a contract is named**.
//!
//! Well-formed here is a *sound interchange*: segments read with the
//! separators `ISA` declares by position; `ISA` opens and `IEA` closes with
//! the same control number and the right group count; every `GS` is closed
//! by a `GE` with the same control number and the right set count; every
//! `ST` by an `SE` with the same control number and the right segment count.
//! That is what a Party's interchange must satisfy before any transaction
//! set in it means anything.
//!
//! Conformance is the *transaction set*: a Location that names this contract
//! with `850:004010` bound has every set's `ST01` held to that identifier and
//! its group's `GS08` to that version, and `850` alone holds the identifier.
//! Every X12 version is a version of this one technology and lives in this
//! repository, as EDIFACT's directories do in its; the segment tables that
//! would hold a set to its version's structure are the next layer here.
//!
//! **Built with its `declaration` feature alone** the crate is
//! [`declaration`].

#[cfg(feature = "declaration")]
pub mod declaration;

#[cfg(feature = "default")]
pub mod segments;
#[cfg(feature = "default")]
pub mod syntax;

#[cfg(feature = "default")]
use std::borrow::Cow;

#[cfg(feature = "default")]
use contract::segment::Segment;
#[cfg(feature = "default")]
use contract::{
    Contract, ContractDescriptor, ContractError, ContractFactory, ContractId, ValidationIssue,
    ValidationResult,
};
#[cfg(feature = "default")]
use stream::BaseStream;
#[cfg(feature = "default")]
use syntax::Interchange;
#[cfg(feature = "default")]
use xcore::settings::Settings;

/// The bound transaction set: identifier, and optionally the version.
#[cfg(feature = "default")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransactionSet {
    pub identifier: String,
    pub version: Option<String>,
}

#[cfg(feature = "default")]
impl TransactionSet {
    /// `850`, `850:004010`, `837:005010X222A1`.
    ///
    /// # Errors
    /// An identifier that is not three digits, or more than two parts.
    pub fn parse(reference: &str) -> Result<Self, ContractError> {
        let parts: Vec<&str> = reference.split(':').map(str::trim).collect();
        let sound = |identifier: &str| {
            identifier.len() == 3 && identifier.bytes().all(|b| b.is_ascii_digit())
        };
        match parts.as_slice() {
            [identifier] if sound(identifier) => Ok(Self {
                identifier: (*identifier).to_string(),
                version: None,
            }),
            [identifier, version] if sound(identifier) && !version.is_empty() => Ok(Self {
                identifier: (*identifier).to_string(),
                version: Some(version.to_ascii_uppercase()),
            }),
            _ => Err(ContractError::new(format!(
                "{reference:?} is not SET or SET:VERSION, the set three digits"
            ))),
        }
    }

    /// `SET:VERSION`, or the set alone, borrowed when it is alone.
    fn reference(&self) -> Cow<'_, str> {
        match &self.version {
            Some(version) => Cow::Owned(format!("{}:{version}", self.identifier)),
            None => Cow::Borrowed(&self.identifier),
        }
    }
}

/// The X12 contract, bare or bound to a transaction set.
#[cfg(feature = "default")]
#[derive(Debug)]
pub struct X12 {
    descriptor: ContractDescriptor,
    transaction_set: Option<TransactionSet>,
}

#[cfg(feature = "default")]
impl X12 {
    /// A sound interchange, of any transaction sets.
    #[must_use]
    pub fn new() -> Self {
        Self {
            descriptor: descriptor("edi-x12".to_string()),
            transaction_set: None,
        }
    }

    /// A sound interchange whose every set is `transaction_set`.
    #[must_use]
    pub fn of(transaction_set: TransactionSet) -> Self {
        Self {
            descriptor: descriptor(format!("edi-x12:{}", transaction_set.reference())),
            transaction_set: Some(transaction_set),
        }
    }

    /// Whether a transaction set is bound.
    #[must_use]
    pub fn is_bound(&self) -> bool {
        self.transaction_set.is_some()
    }
}

#[cfg(feature = "default")]
impl Default for X12 {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(feature = "default")]
fn descriptor(id: String) -> ContractDescriptor {
    ContractDescriptor {
        id: ContractId(id),
        version: "1".to_string(),
        representation: "application/EDI-X12".to_string(),
    }
}

#[cfg(feature = "default")]
impl Contract for X12 {
    fn descriptor(&self) -> &ContractDescriptor {
        &self.descriptor
    }

    fn identify(&self, stream: &BaseStream) -> Result<bool, ContractError> {
        if stream.media_type().is_some_and(|m| {
            contract::media::essence(m).eq_ignore_ascii_case("application/EDI-X12")
        }) {
            return Ok(true);
        }
        Ok(stream.load()?.starts_with(b"ISA"))
    }

    fn validate(&self, stream: &BaseStream) -> Result<ValidationResult, ContractError> {
        let text = match contract::text(stream)? {
            Ok(text) => text,
            Err(error) => {
                return Ok(ValidationResult::of(vec![ValidationIssue::malformed(
                    format!("not text: {error}"),
                )]));
            }
        };
        let interchange = match Interchange::parse(text) {
            Ok(interchange) => interchange,
            Err(unsound) => return Ok(ValidationResult::of(vec![unsound])),
        };
        let mut issues = interchange.soundness();
        if let Some(wanted) = &self.transaction_set {
            for (ordinal, header, group) in interchange.transaction_sets() {
                if let Some(message) = mismatch(wanted, header, group) {
                    issues.push(ValidationIssue::new(
                        "transaction-set",
                        message,
                        Some(format!("set {ordinal}")),
                    ));
                }
            }
        }
        Ok(ValidationResult::of(issues))
    }
}

/// Why an `ST` is not the bound set, or `None` when it is.
#[cfg(feature = "default")]
fn mismatch(wanted: &TransactionSet, header: &Segment, group: Option<&Segment>) -> Option<String> {
    let identifier = header.simple(1);
    if identifier != wanted.identifier {
        return Some(format!(
            "is {identifier}, the contract is {}",
            wanted.identifier
        ));
    }
    // The bound version is upper case, so `GS08` is compared ignoring case
    // and told upper-cased, as it was compared.
    if let Some(version) = &wanted.version {
        let actual = group.map_or("", |g| g.simple(8));
        if !actual.eq_ignore_ascii_case(version) {
            return Some(format!(
                "is {identifier} {}, the contract is {}",
                actual.to_ascii_uppercase(),
                wanted.reference()
            ));
        }
    }
    None
}

/// Loads the contract a Location names: an empty reference is the bare
/// contract, anything else a transaction set, `850` or `850:004010`.
#[cfg(feature = "default")]
#[derive(Debug)]
pub struct X12Factory;

#[cfg(feature = "default")]
impl ContractFactory for X12Factory {
    fn technology(&self) -> &'static str {
        declaration::NAME
    }

    fn settings(&self) -> &'static Settings {
        declaration::SETTINGS
    }

    fn load(&self, reference: &str) -> Result<Box<dyn Contract>, ContractError> {
        if reference.trim().is_empty() {
            return Ok(Box::new(X12::new()));
        }
        Ok(Box::new(X12::of(TransactionSet::parse(reference)?)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use contract::fixture::stream_as as stream;
    use stream::XmipStream;
    use xcore::XmipStreamId;

    const ORDER: &str = "ISA*00*          *00*          *ZZ*SENDER         *ZZ*RECEIVER       \
*260908*1030*U*00401*000000001*0*P*>~GS*PO*SENDER*RECEIVER*20260908*1030*1*X*004010~\
ST*850*0001~BEG*00*SA*PO4711**20260908~PO1*1*2*EA*10.00**VP*X001~SE*4*0001~\
GE*1*1~IEA*1*000000001~";

    #[test]
    fn a_sound_interchange_holds_bare_and_bound() {
        const LOOKED: &str = "a Stream in memory should be looked at";
        const JUDGED: &str = "a Stream in memory should be judged";
        let bare = X12::new();
        assert!(bare.identify(&stream(ORDER, None)).expect(LOOKED));
        let typed = stream("x", Some("application/edi-x12; charset=us-ascii"));
        assert!(bare.identify(&typed).expect(LOOKED));
        assert!(!bare.identify(&stream("UNB+", None)).expect(LOOKED));
        assert!(bare.validate(&stream(ORDER, None)).expect(JUDGED).valid);
        let bound = X12Factory
            .load("850:004010")
            .expect("a set and version should bind");
        assert_eq!(bound.descriptor().id.0, "edi-x12:850:004010");
        assert!(bound.validate(&stream(ORDER, None)).expect(JUDGED).valid);
        let set = TransactionSet::parse("850").expect("a set alone should read");
        assert!(X12::of(set).is_bound());
        let blank = X12Factory
            .load(" ")
            .expect("a blank reference should load the bare contract");
        assert!(!blank.descriptor().id.0.contains(':'));
    }

    #[test]
    fn a_set_or_version_that_is_not_the_contract_is_named() {
        const JUDGED: &str = "a Stream in memory should be judged";
        let set = TransactionSet::parse("810:004010").expect("a set and version should read");
        let result = X12::of(set).validate(&stream(ORDER, None)).expect(JUDGED);
        assert!(!result.valid);
        assert_eq!(result.issues[0].code, "transaction-set");
        assert_eq!(result.issues[0].message, "is 850, the contract is 810");
        assert_eq!(result.issues[0].path.as_deref(), Some("set 1"));
        let set = TransactionSet::parse("850:005010").expect("a set and version should read");
        let result = X12::of(set).validate(&stream(ORDER, None)).expect(JUDGED);
        assert_eq!(
            result.issues[0].message,
            "is 850 004010, the contract is 850:005010"
        );
    }

    #[test]
    fn what_is_unsound_does_not_hold() {
        const JUDGED: &str = "a Stream in memory should be judged";
        let result = X12::new()
            .validate(&stream(&ORDER.replace("IEA*1*", "IEA*2*"), None))
            .expect(JUDGED);
        assert!(!result.valid);
        assert_eq!(result.issues[0].code, "envelope");
        let result = X12::new()
            .validate(&stream("ISA*short~", None))
            .expect(JUDGED);
        assert_eq!(result.issues[0].code, "malformed");
        let binary = XmipStream::new(XmipStreamId::new(1), vec![0xff, 0xfe], None);
        assert!(!X12::new().validate(&binary).expect(JUDGED).valid);
        assert!(TransactionSet::parse("85").is_err());
        assert!(TransactionSet::parse("850:").is_err());
        assert!(TransactionSet::parse("a:b:c").is_err());
    }

    #[test]
    fn edi_x12_declares_its_settings_and_reads_through_them() {
        use declaration::SETTINGS;
        use xcore::settings::{Applies, given};
        SETTINGS.assert_sound();
        assert!(X12Factory.open(Applies::Both, &[]).is_ok(), "bare");
        let bound = X12Factory
            .open(Applies::Receive, &[given("reference", "850:004010")])
            .expect("a reference setting should bind");
        assert!(bound.descriptor().id.0.contains("edi-x12:850:004010"));
        let refused = X12Factory
            .open(Applies::Send, &[given("unheard_of", "x")])
            .err()
            .expect("an unknown setting should be refused");
        assert!(
            refused.message.contains("unheard_of"),
            "{}",
            refused.message
        );
    }
}
