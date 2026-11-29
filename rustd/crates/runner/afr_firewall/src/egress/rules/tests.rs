#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test module: a batch the test built itself parses, and has the rules it reads"
)]

use std::net::Ipv4Addr;

use netlink_packet_core::{NLM_F_ACK, NetlinkMessage};
use netlink_packet_netfilter::nftables::{
    Bitwise, ChainAttribute, Cmp, DataAttribute, ExpressionAttribute, Expressions, ListAttribute,
    NfTablesMessage, RuleAttribute, SetElementList, TableAttribute, TableFlags,
};
use netlink_packet_netfilter::{NetfilterMessage, NetfilterMessageInner};

use super::{install, names, remove, u8_of, u16_of, u32_of, uninstall};
use crate::egress::slot::Slot;
use crate::egress::testing::{DELTABLE, Fake, Protocol, round_trip};

/// Every message of a batch, as the kernel would read it back.
pub(super) fn read_back(
    batch: Vec<NetlinkMessage<NetfilterMessage>>,
) -> Vec<NetfilterMessageInner> {
    batch
        .into_iter()
        .map(|message| round_trip(message).inner)
        .collect()
}

/// The `nf_tables` messages between a batch's two ends.
pub(super) fn tables(inners: &[NetfilterMessageInner]) -> Vec<&NfTablesMessage> {
    inners
        .iter()
        .filter_map(|inner| match inner {
            NetfilterMessageInner::NfTables(message) => Some(message),
            _ => None,
        })
        .collect()
}

/// Each rule's chain and expressions, in order.
pub(super) fn rules(messages: &[&NfTablesMessage]) -> Vec<(String, Vec<Expressions>)> {
    messages
        .iter()
        .filter_map(|message| match message {
            NfTablesMessage::NewRule(rule) => Some(rule),
            _ => None,
        })
        .map(|rule| {
            let mut chain = String::new();
            let mut expressions = Vec::new();
            for attribute in &rule.attributes {
                match attribute {
                    RuleAttribute::Chain(name) => chain.clone_from(name),
                    RuleAttribute::Expressions(list) => expressions = data(list),
                    _ => {}
                }
            }
            (chain, expressions)
        })
        .collect()
}

fn data(list: &[ListAttribute<ExpressionAttribute>]) -> Vec<Expressions> {
    list.iter()
        .filter_map(|element| match element {
            ListAttribute::Element(attributes) => {
                attributes.iter().find_map(|attribute| match attribute {
                    ExpressionAttribute::Data(expression) => Some(expression.clone()),
                    _ => None,
                })
            }
            _ => None,
        })
        .collect()
}

/// The value a comparison is made against.
pub(super) fn compared(expression: &Expressions) -> Option<Vec<u8>> {
    match expression {
        Expressions::Cmp(parts) => parts.iter().find_map(|part| match part {
            Cmp::Data(DataAttribute::Value(value)) => Some(value.clone()),
            _ => None,
        }),
        _ => None,
    }
}

/// Each chain's policy, in order.
fn policies(messages: &[&NfTablesMessage]) -> Vec<u32> {
    messages
        .iter()
        .filter_map(|message| match message {
            NfTablesMessage::NewChain(chain) => {
                chain
                    .attributes
                    .iter()
                    .find_map(|attribute| match attribute {
                        ChainAttribute::Policy(policy) => Some(*policy),
                        _ => None,
                    })
            }
            _ => None,
        })
        .collect()
}

/// How many keys the batch fills the set with, when it fills it.
fn filled(messages: &[&NfTablesMessage]) -> Option<usize> {
    messages.iter().find_map(|message| match message {
        NfTablesMessage::NewSetElement(elements) => {
            elements
                .attributes
                .iter()
                .find_map(|attribute| match attribute {
                    SetElementList::Elements(keys) => Some(keys.len()),
                    _ => None,
                })
        }
        _ => None,
    })
}

/// The batch builds one table whole: its set, filled; three chains accepting
/// by policy; seven forward rules, one input rule and one translation rule, each
/// asking an acknowledgement and every one surviving the kernel's encoding.
#[test]
fn test_the_table_is_built_in_one_batch() {
    let slot = Slot::new(5).unwrap();
    let batch = install(
        slot,
        &[
            Ipv4Addr::new(104, 16, 0, 35),
            Ipv4Addr::new(151, 101, 0, 223),
        ],
    );
    let asking: Vec<bool> = batch
        .iter()
        .map(|message| message.header.flags & NLM_F_ACK != 0)
        .collect();

    let inners = read_back(batch);
    let messages = tables(&inners);
    let chains: Vec<_> = rules(&messages)
        .into_iter()
        .map(|(chain, _)| chain)
        .collect();

    assert!(
        matches!(inners.first(), Some(NetfilterMessageInner::None(_))),
        "begins"
    );
    assert!(
        matches!(inners.last(), Some(NetfilterMessageInner::None(_))),
        "ends"
    );
    assert_eq!(asking.iter().filter(|&&asks| asks).count(), messages.len());
    assert!(matches!(messages[0], NfTablesMessage::NewTable(_)));
    let policies = policies(&messages);
    assert_eq!(policies, [1, 1, 1], "every chain accepts by policy");
    assert_eq!(filled(&messages), Some(2));
    assert_eq!(
        chains,
        [
            "forward",
            "forward",
            "forward",
            "forward",
            "forward",
            "forward",
            "forward",
            "input",
            "postrouting"
        ]
    );
}

/// The table asks to be owned by the socket that builds it, so no other
/// process may delete or flush it, and to persist past that socket, so a
/// runner that dies leaves it in force.
#[test]
fn test_the_table_is_owned_by_its_builder() {
    let inners = read_back(install(Slot::new(4).unwrap(), &[]));

    let flags: Vec<&TableFlags> = tables(&inners)
        .iter()
        .filter_map(|message| match message {
            NfTablesMessage::NewTable(table) => {
                table
                    .attributes
                    .iter()
                    .find_map(|attribute| match attribute {
                        TableAttribute::Flags(flags) => Some(flags),
                        _other => None,
                    })
            }
            _other => None,
        })
        .collect();
    assert_eq!(
        flags,
        [&(TableFlags::Owner | TableFlags::Persisent)],
        "NFT_TABLE_F_OWNER and NFT_TABLE_F_PERSIST"
    );
}

#[test]
fn test_an_empty_allowlist_fills_nothing() {
    let messages = read_back(install(Slot::new(5).unwrap(), &[]));

    assert!(
        !tables(&messages)
            .iter()
            .any(|message| matches!(message, NfTablesMessage::NewSetElement(_)))
    );
}

/// Every rule names the slot's link whole, padded as the kernel compares
/// names, so `afv1` never matches `afv12`; the resolver port is closed on both
/// transports before anything is accepted.
#[test]
fn test_every_rule_is_scoped_to_its_link() {
    let messages = read_back(install(Slot::new(1).unwrap(), &[]));
    let mut name = b"afv1".to_vec();
    name.resize(16, 0);

    let rules = rules(&tables(&messages));

    for (chain, expressions) in &rules {
        let names_link = expressions
            .iter()
            .filter_map(compared)
            .any(|value| value == name);
        assert!(names_link, "{chain}: {expressions:?}");
    }
    let dns: Vec<_> = rules[1..3]
        .iter()
        .map(|(_, expressions)| (compared(&expressions[3]), compared(&expressions[5])))
        .collect();
    assert_eq!(
        dns,
        [
            (Some(vec![6]), Some(vec![0, 53])),
            (Some(vec![17]), Some(vec![0, 53]))
        ]
    );
}

/// Translation takes only the slot's own `/30`, leaving another link: the
/// network compared is the slot's, under a `/30` mask.
#[test]
fn test_translation_takes_only_the_slots_network() {
    let messages = read_back(install(Slot::new(9).unwrap(), &[]));
    let rules = rules(&tables(&messages));
    let (_, translation) = rules.last().unwrap();

    let mask = translation.iter().find_map(|expression| match expression {
        Expressions::Bitwise(parts) => parts.iter().find_map(|part| match part {
            Bitwise::Mask(DataAttribute::Value(mask)) => Some(mask.clone()),
            _ => None,
        }),
        _ => None,
    });

    assert_eq!(mask, Some(vec![255, 255, 255, 252]));
    assert_eq!(compared(&translation[4]), Some(vec![10, 69, 9, 0]));
    assert!(
        matches!(translation.last(), Some(Expressions::Other { expression_type, .. }) if expression_type == "masq")
    );
}

/// Removal deletes the table whole; a table already gone is removed, any other
/// refusal is the kernel's answer.
#[test]
fn test_removing_a_table_tolerates_only_its_absence() {
    let removal = tables(&read_back(uninstall("afegress5"))).len();
    let gone = Fake::default().refusing(Protocol::Netfilter, DELTABLE, libc::ENOENT);
    let denied = Fake::default().refusing(Protocol::Netfilter, DELTABLE, libc::EPERM);

    remove(&mut gone.open_netfilter(), "afegress5").unwrap();
    let refused = remove(&mut denied.open_netfilter(), "afegress5").unwrap_err();

    assert_eq!(removal, 1);
    assert_eq!(refused.raw_os_error(), Some(libc::EPERM));
}

/// The listing keeps the tables carrying the prefix and nothing else.
#[test]
fn test_only_prefixed_tables_are_listed() {
    let kernel = Fake::default().holding(&["filter", "afegress2", "nat", "afegress40"], &[]);

    let listed = names(&mut kernel.open_netfilter(), "afegress").unwrap();

    assert_eq!(listed, ["afegress2", "afegress40"]);
}

/// A kernel number `libc` spells as an `int` keeps its value in the width a
/// netlink field holds it in, and one past that width, or a negative one in an
/// unsigned field, is refused.
#[test]
fn test_a_kernel_number_narrows_unchanged_or_not_at_all() {
    let getchain = (libc::NFNL_SUBSYS_NFTABLES << 8) | libc::NFT_MSG_GETCHAIN;

    assert_eq!(u16_of(getchain), 0x0a04); // pin test: literal is the contract
    assert_eq!(u8_of(libc::IPPROTO_UDP), 17); // pin test: literal is the contract
    assert_eq!(u32_of(libc::NF_ACCEPT), 1); // pin test: literal is the contract
    let _refused = std::panic::catch_unwind(|| u8_of(getchain)).unwrap_err();
    for negative in [libc::NFT_RETURN, libc::NFT_JUMP] {
        let _refused = std::panic::catch_unwind(|| u32_of(negative)).unwrap_err();
    }
}

/// Every range a guarded slot drops is one the address rule blocks, at both
/// its ends, and the addresses just outside each are ones it does not; so the
/// table and the rule cannot disagree about a reserved address.
#[test]
fn test_every_dropped_range_is_one_the_address_rule_blocks() {
    for (network, prefix_len) in super::RESERVED {
        let first = u32::from(network);
        let last = first | (u32::MAX >> prefix_len);
        for inside in [first, last] {
            let address = std::net::IpAddr::V4(inside.into());
            assert!(af_core::net::is_blocked(address), "{address} is blocked");
        }
    }
    for outside in [
        [9, 255, 255, 255],
        [11, 0, 0, 0],
        [100, 63, 255, 255],
        [100, 128, 0, 0],
        [223, 255, 255, 255],
    ] {
        let address = std::net::IpAddr::V4(outside.into());
        assert!(
            !af_core::net::is_blocked(address),
            "{address} is not blocked"
        );
    }
}
