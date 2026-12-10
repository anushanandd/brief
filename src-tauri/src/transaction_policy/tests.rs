use super::*;
use crate::insights::benefits::Catalog;
use serde_json::{json, Value};

/// The policy's classification, with the example card's statement credits known.
fn classify(t: &Transaction) -> Classification {
    super::classify(t, &Catalog::example())
}

/// The policy over JSON rows, as the renderer reads them: the rows are rewritten classified.
fn apply(
    rows: &mut [Value],
    accounts: &[Value],
    annotations: &BTreeMap<String, Annotation>,
) -> Result<(), String> {
    let mut transactions = rows
        .iter()
        .map(|row| serde_json::from_value::<Transaction>(row.clone()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "Invalid saved transaction")?;
    let names = accounts.iter().filter_map(|account| {
        Some((
            account["id"].as_str()?,
            account["name"].as_str()?,
            account["type"].as_str().unwrap_or_default(),
        ))
    });
    super::apply(&mut transactions, names, annotations, &Catalog::example());
    for (row, transaction) in rows.iter_mut().zip(&transactions) {
        *row = serde_json::to_value(transaction).map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn transaction(merchant: &str, category: &str, amount: f64) -> Transaction {
    serde_json::from_value(
        json!({"id":"synthetic", "merchant":merchant, "category":category,
        "amount":amount, "account":"Example", "date":"2026-09-18", "pending":false}),
    )
    .unwrap()
}

#[test]
fn financial_policy_handles_overrides_signs_and_reimbursements() {
    for (merchant, category, amount, mark, kind, spending) in [
        (
            "Zelle receipt",
            "Transfer",
            100.0,
            Mark::Transfer,
            Kind::Transfer,
            false,
        ),
        (
            "Zelle payment",
            "Transfer",
            -100.0,
            Mark::Transfer,
            Kind::Transfer,
            false,
        ),
        (
            "Zelle receipt",
            "Reimbursement",
            100.0,
            Mark::Refund,
            Kind::Reimbursement,
            false,
        ),
        (
            "INTEREST",
            "Income",
            10.0,
            Mark::Interest,
            Kind::Interest,
            false,
        ),
        (
            "Dividend TEST",
            "Income",
            10.0,
            Mark::Dividend,
            Kind::Dividend,
            false,
        ),
        (
            "Example payroll",
            "Income",
            10.0,
            Mark::Income,
            Kind::Income,
            false,
        ),
        (
            "Airline fee reimbursement",
            "Bank Fees",
            25.0,
            Mark::Refund,
            Kind::Reimbursement,
            false,
        ),
        ("Annual fee", "Bank Fees", -25.0, Mark::Fee, Kind::Fee, true),
        (
            "Bank fee reversal",
            "Fees",
            4.0,
            Mark::Refund,
            Kind::Fee,
            false,
        ),
        (
            "Tax withholding",
            "Other",
            -10.0,
            Mark::Initial,
            Kind::Tax,
            true,
        ),
        ("Cafe", "Dining", -20.0, Mark::Initial, Kind::Expense, true),
        ("Cafe", "Dining", 0.0, Mark::Initial, Kind::Other, false),
        (
            "AUTOPAY PAYMENT",
            "Loan Payments",
            -20.0,
            Mark::Payment,
            Kind::Transfer,
            false,
        ),
        (
            "Transfer money from a brokerage account",
            "Transfer",
            500.0,
            Mark::Transfer,
            Kind::Transfer,
            false,
        ),
        (
            "Shared expense repayment",
            "Other",
            20.0,
            Mark::Initial,
            Kind::Reimbursement,
            false,
        ),
        (
            "Synthetic lender",
            "Loan Disbursements",
            1_000.0,
            Mark::Transfer,
            Kind::Transfer,
            false,
        ),
    ] {
        let result = classify(&transaction(merchant, category, amount));
        assert_eq!(
            (result.mark, result.kind, result.spending),
            (mark, kind, spending),
            "{merchant}"
        );
    }
    let mut t = transaction("Example", "Other", 10.0);
    t.description = Some("ZELLE receipt".into());
    // Money received through Zelle is not income on its own.
    assert_eq!(classify(&t).kind, Kind::Other);
    assert!(classify(&t).zelle);
    t.description = Some("NotZelle receipt".into());
    assert!(!classify(&t).zelle);
}

#[test]
fn a_chosen_category_decides_spending_whatever_the_merchant_is_called() {
    let mut values = [
        ("rent", "Online Payment To Example Landlord", "Rent"),
        ("phone", "Example Wireless Autopay", "Utilities"),
        ("gym", "ACH Debit Example Gym", "Personal Care"),
        ("sent", "Example Wire Transfer", "Transfer"),
    ]
    .map(|(id, merchant, _)| {
        let mut value = serde_json::to_value(transaction(merchant, "Other", -100.0)).unwrap();
        value["id"] = id.into();
        value
    })
    .to_vec();
    let annotations = [
        ("rent", "Rent"),
        ("phone", "Utilities"),
        ("gym", "Personal Care"),
        ("sent", "Transfer"),
    ]
    .into_iter()
    .map(|(id, category)| (id.to_owned(), chose(category)))
    .collect();
    apply(&mut values, &[], &annotations).unwrap();
    for value in &values[..3] {
        assert_eq!(
            value["classification"]["kind"], "expense",
            "{}",
            value["id"]
        );
        assert_eq!(value["classification"]["spending"], true, "{}", value["id"]);
    }
    assert_eq!(values[3]["classification"]["kind"], "transfer");
    assert_eq!(values[3]["classification"]["spending"], false);

    // A suggestion is chosen for you, so it too is read by its own name.
    let mut transactions = ["a", "b", "c"].map(|id| {
        let mut t = purchase(id, "Example Autopay", "Shopping", "2026-09-01");
        t.category_detail = Some("GENERAL_MERCHANDISE_OTHER_GENERAL_MERCHANDISE".into());
        t
    });
    let result = suggest(
        &mut transactions,
        &[("a", "Utilities"), ("b", "Utilities")],
        &[],
        None,
    );
    assert_eq!(
        result[2],
        ("c".into(), "Utilities".into(), CategorySource::Suggested)
    );
    assert!(transactions[2].classification.as_ref().unwrap().spending);
}

#[test]
fn spending_is_never_a_transfer() {
    let mut values = [
        ("ach", "ACH Debit Example", "Other"),
        ("wire", "Wire Out Example", "Other"),
        ("autopay", "Example Wireless Autopay", "Utilities"),
        ("chosen", "Example Store", "Shopping"),
    ]
    .map(|(id, merchant, category)| {
        let mut value = serde_json::to_value(transaction(merchant, category, -100.0)).unwrap();
        value["id"] = id.into();
        value
    })
    .to_vec();
    let annotations = BTreeMap::from([("chosen".to_owned(), chose("Credit Card Payment"))]);
    apply(&mut values, &[], &annotations).unwrap();
    for value in &values {
        let classification = &value["classification"];
        assert!(
            !(classification["spending"] == true && classification["kind"] == "transfer"),
            "{}",
            value["id"]
        );
    }
    assert_eq!(values[0]["classification"]["kind"], "expense");
    assert_eq!(values[3]["classification"]["kind"], "transfer");
}

#[test]
fn an_other_payback_leaves_your_share_at_the_purchase_amount() {
    let share = |annotations: &[(&str, Annotation)]| {
        let mut transactions = vec![
            purchase("tickets", "Example Theater", "Entertainment", "2026-09-10"),
            transaction("Zelle from Example Friend", "Transfer In", 50.0),
            transaction("Zelle from Example Cousin", "Transfer In", 30.0),
        ];
        transactions[0].amount = -150.0;
        transactions[1].id = "friend".into();
        transactions[2].id = "cousin".into();
        let annotations = annotations
            .iter()
            .map(|(id, annotation)| ((*id).to_owned(), annotation.clone()))
            .collect();
        super::apply(&mut transactions, [], &annotations, &Catalog::example());
        your_shares(&mut transactions);
        transactions[0].your_share
    };
    let repays = |other: bool| Annotation {
        refund_of: Some("tickets".into()),
        other: other.then_some(true),
        ..Default::default()
    };
    assert_eq!(share(&[]), None);
    assert_eq!(
        share(&[("friend", repays(false)), ("cousin", repays(false))]),
        Some(-70.0)
    );
    // A payback marked someone else's never left your spending, so your share is the purchase.
    assert_eq!(share(&[("cousin", repays(true))]), Some(-150.0));
    // A purchase made for someone else is none of yours.
    let theirs = Annotation {
        other: Some(true),
        ..Default::default()
    };
    assert_eq!(
        share(&[("tickets", theirs), ("friend", repays(false))]),
        None
    );
}

#[test]
fn an_unpaired_ach_debit_is_spending() {
    let read = |merchant: &str, amount: f64| {
        let mut values =
            vec![serde_json::to_value(transaction(merchant, "Other", amount)).unwrap()];
        values[0]["accountId"] = "plaid:checking".into();
        apply(&mut values, &accounts(), &BTreeMap::new()).unwrap();
        let classification = &values[0]["classification"];
        (
            classification["kind"].as_str().unwrap().to_owned(),
            classification["spending"].as_bool().unwrap(),
        )
    };
    // These words say how the money moved, not what it paid for.
    for merchant in [
        "ACH DEBIT EXAMPLE ELECTRIC",
        "Wire Out Example",
        "Example Wireless Autopay",
        "Example Water Bill Payment",
    ] {
        assert_eq!(
            read(merchant, -100.0),
            ("expense".into(), true),
            "{merchant}"
        );
    }
    // These say what it was.
    for merchant in [
        "Online Transfer To Example",
        "Credit Card Payment Example",
        "Loan Payment Example",
    ] {
        assert_eq!(
            read(merchant, -100.0),
            ("transfer".into(), false),
            "{merchant}"
        );
    }
    // Money in by ACH is a transfer, as it was.
    assert_eq!(
        read("ACH CREDIT EXAMPLE", 100.0),
        ("transfer".into(), false)
    );
}

#[test]
fn an_ach_debit_that_meets_its_other_leg_is_a_transfer() {
    let mut values = vec![
        filed("sent", "plaid:checking", "2026-09-01", -300.0, "Other", ""),
        filed("arrived", "plaid:savings", "2026-09-02", 300.0, "Other", ""),
    ];
    values[0]["merchant"] = "ACH DEBIT EXAMPLE SAVINGS".into();
    values[1]["merchant"] = "ACH CREDIT EXAMPLE CHECKING".into();
    apply(&mut values, &accounts(), &BTreeMap::new()).unwrap();
    for value in &values {
        assert_eq!(
            value["classification"]["kind"], "transfer",
            "{}",
            value["id"]
        );
        assert_eq!(
            value["classification"]["spending"], false,
            "{}",
            value["id"]
        );
    }
    assert_eq!(values[0]["transferPairId"], "arrived");
}

#[test]
fn payment_app_outflows_are_spending_unless_recategorized() {
    // The engine already files Plaid's payment-app outflows under the people category;
    // a Zelle payment Plaid calls an account transfer is converted here.
    let mut venmo = transaction("Venmo", PEOPLE_CATEGORY, -42.0);
    venmo.category_detail = Some("TRANSFER_OUT_TRANSFER_OUT_FROM_APPS".into());
    let mut zelle = transaction("Example Person", "Transfers", -60.0);
    zelle.category_detail = Some("TRANSFER_OUT_ACCOUNT_TRANSFER".into());
    zelle.description = Some("Zelle payment to Example".into());
    let mut own = transaction("Savings", "Transfers", -500.0);
    own.category_detail = Some("TRANSFER_OUT_ACCOUNT_TRANSFER".into());
    let mut values = [venmo, zelle, own]
        .map(|t| serde_json::to_value(t).unwrap())
        .to_vec();
    for (index, value) in values.iter_mut().enumerate() {
        value["id"] = format!("t{index}").into();
    }
    let mut manual = values.clone();
    apply(&mut values, &[], &BTreeMap::new()).unwrap();
    for value in &values[..2] {
        assert_eq!(value["category"], PEOPLE_CATEGORY);
        assert_eq!(value["classification"]["kind"], "expense");
        assert_eq!(value["classification"]["spending"], true);
    }
    assert_eq!(values[1]["providerCategory"], "Transfers");
    assert_eq!(values[1]["subcategory"], "Zelle");
    assert_eq!(values[2]["classification"]["kind"], "transfer");
    // Choosing Transfer by hand keeps an own-account move out of spending.
    let annotations = BTreeMap::from([(
        "t0".into(),
        Annotation {
            category: Some("Transfer".into()),
            ..Default::default()
        },
    )]);
    apply(&mut manual, &[], &annotations).unwrap();
    assert_eq!(manual[0]["classification"]["kind"], "transfer");
}

/// `pair_transfers` as it was before legs were bucketed by amount: every leg against every leg.
fn pair_transfers_pairwise(transactions: &mut [Transaction], types: &BTreeMap<&str, &str>) {
    for t in transactions.iter_mut() {
        t.transfer_pair_id = None;
    }
    let mut legs = transactions
        .iter()
        .enumerate()
        .filter_map(|(index, t)| leg(index, t, types))
        .collect::<Vec<_>>();
    legs.sort_by(|left, right| {
        (left.date, &transactions[left.index].id).cmp(&(right.date, &transactions[right.index].id))
    });
    let mut paired = vec![false; legs.len()];
    let mut pairs = Vec::new();
    for mixed in [false, true] {
        for out in 0..legs.len() {
            if paired[out] || legs[out].cents > 0 {
                continue;
            }
            let Some(into) = (0..legs.len())
                .filter(|&into| {
                    !paired[into]
                        && legs[into].cents == -legs[out].cents
                        && legs[out].pairs_with(&legs[into], mixed)
                })
                .min_by_key(|&into| (legs[into].date - legs[out].date).num_days().abs())
            else {
                continue;
            };
            paired[out] = true;
            paired[into] = true;
            pairs.push((out, into));
        }
    }
    for (out, into) in pairs {
        let (sent, arrived) = (legs[out].index, legs[into].index);
        transactions[sent].transfer_pair_id = Some(transactions[arrived].id.clone());
        transactions[arrived].transfer_pair_id = Some(transactions[sent].id.clone());
        let (filed, transfer) = match (legs[out].transfer, legs[into].transfer) {
            (true, false) => (arrived, sent),
            (false, true) => (sent, arrived),
            _ => continue,
        };
        let category = transactions[transfer].category.clone();
        let leg = &mut transactions[filed];
        if leg.provider_category.is_none() {
            leg.provider_category = Some(leg.category.clone());
        }
        leg.category = category;
        leg.subcategory = None;
        if let Some(classification) = leg.classification.as_mut() {
            classification.kind = Kind::Transfer;
            classification.mark = Mark::Transfer;
            classification.spending = false;
        }
    }
}

#[test]
fn transfers_pair_as_the_pairwise_scan_paired_them() {
    // splitmix64, as `synthetic.rs` seeds its life.
    let mut state = 0x5EED_u64;
    let mut below = |bound: u64| {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) % bound
    };
    let accounts = [
        "plaid:checking",
        "plaid:savings",
        "plaid:card",
        "snaptrade:brokerage",
    ];
    let kinds = [
        Kind::Transfer,
        Kind::Transfer,
        Kind::Income,
        Kind::Expense,
        Kind::Other,
        Kind::Reimbursement,
    ];
    let categories = [
        "Transfer",
        "Income",
        "Loan Payments",
        PEOPLE_CATEGORY,
        "Shops",
    ];
    let sources = [
        Some(CategorySource::Provider),
        Some(CategorySource::Provider),
        Some(CategorySource::Manual),
        None,
    ];
    let (mut pairs, mut refiled) = (0, 0);
    for _ in 0..20 {
        let mut legs = (0..300)
            .map(|index| {
                let amount = [25.0, 50.0, 100.0, 250.0][below(4) as usize]
                    * if below(2) == 0 { 1.0 } else { -1.0 };
                let mut t = transaction("Synthetic", categories[below(5) as usize], amount);
                t.id = format!("leg-{:03}", below(1000));
                t.account_id = (below(20) != 0).then(|| accounts[below(4) as usize].into());
                t.date = format!("2026-09-{:02}", 1 + below(28));
                t.posted_on = (below(4) == 0).then(|| format!("2026-09-{:02}", 1 + below(28)));
                t.pending = below(15) == 0;
                t.other = below(20) == 0;
                t.category_source = sources[below(4) as usize];
                t.category_detail = (below(15) == 0).then(|| "TRANSFER_IN_FROM_APPS".into());
                t.provider_category = (below(3) == 0).then(|| "Provider".into());
                t.subcategory = Some("Sub".into());
                t.transfer_pair_id = (index % 7 == 0).then(|| "stale".into());
                t.classification = Some(Classification {
                    mark: if below(8) == 0 {
                        Mark::Cash
                    } else {
                        Mark::Payment
                    },
                    kind: kinds[below(6) as usize].clone(),
                    spending: true,
                    credit: false,
                    zelle: below(20) == 0,
                    others_spending: false,
                });
                t
            })
            .collect::<Vec<_>>();
        let types = BTreeMap::from([("plaid:card", "credit")]);
        let mut expected = legs.clone();
        pair_transfers_pairwise(&mut expected, &types);
        pair_transfers(&mut legs, &types);
        assert_eq!(
            serde_json::to_value(&legs).unwrap(),
            serde_json::to_value(&expected).unwrap()
        );
        pairs += expected
            .iter()
            .filter(|t| t.transfer_pair_id.is_some())
            .count();
        refiled += expected.iter().filter(|t| t.subcategory.is_none()).count();
    }
    assert!(
        pairs > 200 && refiled > 20,
        "{pairs} paired, {refiled} refiled"
    );
}

#[test]
fn an_own_transfer_filed_as_income_or_spending_is_a_transfer() {
    let leg = |id: &str, account: &str, date: &str, amount: f64, category: &str, code: &str| {
        let mut t = transaction("Instant payment", category, amount);
        t.category_detail = Some(code.into());
        let mut value = serde_json::to_value(t).unwrap();
        value["id"] = id.into();
        value["accountId"] = account.into();
        value["date"] = date.into();
        value
    };
    let mut values = vec![
        leg(
            "sent",
            "plaid:checking",
            "2026-05-04",
            -250.0,
            "Transfers",
            "TRANSFER_OUT_ACCOUNT_TRANSFER",
        ),
        leg(
            "arrived",
            "plaid:brokerage-cash",
            "2026-05-02",
            250.0,
            "Income",
            "INCOME_OTHER_INCOME",
        ),
        // A paycheck has no matching leg from another account, so it stays income.
        leg(
            "paycheck",
            "plaid:checking",
            "2026-05-03",
            250.0,
            "Income",
            "INCOME_WAGES",
        ),
        // One sent leg pairs once, with the nearest arrival: this one stays income.
        leg(
            "again",
            "plaid:savings",
            "2026-05-01",
            250.0,
            "Income",
            "INCOME_OTHER_INCOME",
        ),
        // A move out of brokerage cash Plaid filed as spending is the other half of a
        // transfer that arrived elsewhere.
        leg(
            "moved",
            "plaid:brokerage-cash",
            "2026-08-13",
            -400.0,
            "Other",
            "GENERAL_SERVICES_OTHER_GENERAL_SERVICES",
        ),
        leg(
            "received",
            "plaid:checking",
            "2026-08-13",
            400.0,
            "Transfers",
            "TRANSFER_IN_ACCOUNT_TRANSFER",
        ),
    ];
    let mut ruled = values.clone();
    apply(&mut values, &[], &BTreeMap::new()).unwrap();
    assert_eq!(values[1]["classification"]["kind"], "transfer");
    assert_eq!(values[1]["category"], "Transfers");
    assert_eq!(values[1]["providerCategory"], "Income");
    assert_eq!(values[2]["classification"]["kind"], "income");
    assert_eq!(values[3]["classification"]["kind"], "income");
    assert_eq!(values[4]["classification"]["kind"], "transfer");
    assert_eq!(values[4]["classification"]["spending"], false);
    assert_eq!(values[4]["providerCategory"], "Other");
    // Both legs of each pair name each other.
    assert_eq!(values[0]["transferPairId"], "arrived");
    assert_eq!(values[1]["transferPairId"], "sent");
    assert!(values[2].get("transferPairId").is_none());
    assert_eq!(values[4]["transferPairId"], "received");
    assert_eq!(values[5]["transferPairId"], "moved");

    // A category chosen by hand keeps its meaning.
    let annotations = BTreeMap::from([(
        "arrived".into(),
        Annotation {
            category: Some("Income".into()),
            ..Default::default()
        },
    )]);
    apply(&mut ruled, &[], &annotations).unwrap();
    assert_eq!(ruled[1]["classification"]["kind"], "income");
    assert!(ruled[1].get("transferPairId").is_none());
}

/// A posted row on `account`, filed by the provider under `category` and Plaid's `code`.
fn filed(id: &str, account: &str, date: &str, amount: f64, category: &str, code: &str) -> Value {
    let mut t = transaction("Example", category, amount);
    t.category_detail = (!code.is_empty()).then(|| code.into());
    let mut value = serde_json::to_value(t).unwrap();
    value["id"] = id.into();
    value["accountId"] = account.into();
    value["date"] = date.into();
    value
}

fn accounts() -> Vec<Value> {
    [
        ("plaid:checking", "checking"),
        ("plaid:savings", "savings"),
        ("plaid:card", "credit"),
    ]
    .map(|(id, kind)| json!({"id": id, "name": id, "type": kind}))
    .to_vec()
}

#[test]
fn an_unrelated_purchase_and_deposit_of_one_amount_do_not_pair() {
    let deposit = || {
        filed(
            "deposit",
            "plaid:checking",
            "2026-09-01",
            200.0,
            "Transfers",
            "TRANSFER_IN_DEPOSIT",
        )
    };
    let mut named = filed(
        "store",
        "plaid:savings",
        "2026-09-03",
        -200.0,
        "Shopping",
        "GENERAL_MERCHANDISE_OTHER_GENERAL_MERCHANDISE",
    );
    named["merchantEntityId"] = "example-store".into();
    let on_card = filed(
        "card",
        "plaid:card",
        "2026-09-03",
        -200.0,
        "Shopping",
        "GENERAL_MERCHANDISE_OTHER_GENERAL_MERCHANDISE",
    );
    for purchase in [named, on_card] {
        let mut values = vec![deposit(), purchase];
        apply(&mut values, &accounts(), &BTreeMap::new()).unwrap();
        assert!(
            values[0].get("transferPairId").is_none(),
            "{}",
            values[1]["id"]
        );
        assert_eq!(values[1]["classification"]["kind"], "expense");
        assert_eq!(values[1]["classification"]["spending"], true);
    }
}

#[test]
fn a_card_refund_never_pairs_with_a_transfer_out() {
    let refund = || {
        let mut value = filed(
            "refund",
            "plaid:card",
            "2026-09-02",
            50.0,
            "Shopping",
            "GENERAL_MERCHANDISE_OTHER_GENERAL_MERCHANDISE",
        );
        value["merchant"] = "Example Store Refund".into();
        value
    };
    let mut values = vec![
        refund(),
        filed(
            "sent",
            "plaid:checking",
            "2026-09-01",
            -50.0,
            "Transfers",
            "TRANSFER_OUT_ACCOUNT_TRANSFER",
        ),
    ];
    apply(&mut values, &accounts(), &BTreeMap::new()).unwrap();
    assert!(values[0].get("transferPairId").is_none());
    assert_eq!(values[0]["classification"]["mark"], "refund");
    // A card's inflow the provider filed elsewhere still receives a card payment.
    let mut values = vec![
        refund(),
        filed(
            "paid",
            "plaid:checking",
            "2026-09-01",
            -50.0,
            "Loan Payments",
            "LOAN_PAYMENTS_CREDIT_CARD_PAYMENT",
        ),
    ];
    apply(&mut values, &accounts(), &BTreeMap::new()).unwrap();
    assert_eq!(values[0]["transferPairId"], "paid");
}

#[test]
fn a_paycheck_never_pairs() {
    let mut values = vec![
        filed(
            "paycheck",
            "plaid:checking",
            "2026-09-01",
            1_000.0,
            "Income",
            "INCOME_WAGES",
        ),
        filed(
            "sent",
            "plaid:savings",
            "2026-09-01",
            -1_000.0,
            "Transfers",
            "TRANSFER_OUT_ACCOUNT_TRANSFER",
        ),
    ];
    apply(&mut values, &accounts(), &BTreeMap::new()).unwrap();
    assert!(values[0].get("transferPairId").is_none());
    assert_eq!(values[0]["classification"]["kind"], "income");
}

#[test]
fn transfers_pair_once_each_and_only_between_your_accounts() {
    let leg = |id: &str, account: &str, date: &str, amount: f64, category: &str, code: &str| {
        let mut t = transaction("Synthetic transfer", category, amount);
        t.category_detail = (!code.is_empty()).then(|| code.into());
        let mut value = serde_json::to_value(t).unwrap();
        value["id"] = id.into();
        value["accountId"] = account.into();
        value["date"] = date.into();
        value
    };
    let card = "LOAN_PAYMENTS_CREDIT_CARD_PAYMENT";
    let out = "TRANSFER_OUT_ACCOUNT_TRANSFER";
    let mut values = vec![
        // The card credits a payment a day before the bank sends it; one credit receives one
        // payment, so a second payment of the same amount stays unpaired.
        leg(
            "credited",
            "plaid:card",
            "2026-10-07",
            85.0,
            "Loan Payments",
            card,
        ),
        leg(
            "paid",
            "plaid:savings",
            "2026-10-08",
            -85.0,
            "Loan Payments",
            card,
        ),
        leg(
            "paid-again",
            "plaid:savings",
            "2026-10-09",
            -85.0,
            "Loan Payments",
            card,
        ),
        // Two equal instant payments to yourself, filed as income, pair one each.
        leg(
            "arrived-1",
            "plaid:checking",
            "2026-05-02",
            250.0,
            "Income",
            "INCOME_OTHER_INCOME",
        ),
        leg(
            "arrived-2",
            "plaid:checking",
            "2026-05-02",
            250.0,
            "Income",
            "INCOME_OTHER_INCOME",
        ),
        leg(
            "sent-1",
            "plaid:bank",
            "2026-05-04",
            -250.0,
            "Transfers",
            out,
        ),
        leg(
            "sent-2",
            "plaid:bank",
            "2026-05-04",
            -250.0,
            "Transfers",
            out,
        ),
        // A leg the provider left uncategorized is the other half of a transfer too.
        leg(
            "moved",
            "plaid:savings",
            "2026-08-13",
            -15.0,
            "Transfers",
            out,
        ),
        leg("received", "plaid:cash", "2026-08-13", 15.0, "Other", ""),
        // Cash withdrawn and money from a person through a payment app never pair.
        leg(
            "atm",
            "plaid:checking",
            "2026-10-01",
            -20.0,
            "Transfers",
            "TRANSFER_OUT_WITHDRAWAL",
        ),
        leg(
            "deposit",
            "plaid:savings",
            "2026-10-01",
            20.0,
            "Transfers",
            "TRANSFER_IN_ACCOUNT_TRANSFER",
        ),
        leg(
            "friend",
            "plaid:cash",
            "2026-06-05",
            30.0,
            "Transfers",
            "TRANSFER_IN_TRANSFER_IN_FROM_APPS",
        ),
        leg(
            "sweep",
            "plaid:checking",
            "2026-06-05",
            -30.0,
            "Transfers",
            out,
        ),
    ];
    apply(&mut values, &[], &BTreeMap::new()).unwrap();
    let pair = |index: usize| values[index].get("transferPairId").and_then(Value::as_str);
    assert_eq!(
        (pair(0), pair(1), pair(2)),
        (Some("paid"), Some("credited"), None)
    );
    assert_eq!(
        (pair(3), pair(4), pair(5), pair(6)),
        (
            Some("sent-1"),
            Some("sent-2"),
            Some("arrived-1"),
            Some("arrived-2")
        )
    );
    assert_eq!((pair(7), pair(8)), (Some("received"), Some("moved")));
    assert_eq!(values[8]["classification"]["kind"], "transfer");
    assert!((9..values.len()).all(|index| pair(index).is_none()));
}

#[test]
fn someone_elses_money_is_neither_spending_nor_income() {
    let mut purchase = transaction("Pharmacy", "Medical", -45.0);
    purchase.id = "purchase".into();
    let mut refund = transaction("Pharmacy refund", "Medical", 5.0);
    refund.id = "refund".into();
    let mut repayment = transaction("Jane Example", "Income", 40.0);
    repayment.id = "repayment".into();
    repayment.description = Some("Zelle payment from Jane Example".into());
    let mut mine = repayment.clone();
    mine.id = "mine".into();
    let mut values = [purchase, refund, repayment, mine]
        .map(|t| serde_json::to_value(t).unwrap())
        .to_vec();
    let other = Annotation {
        other: Some(true),
        ..Default::default()
    };
    let annotations = BTreeMap::from([
        ("purchase".into(), other.clone()),
        (
            "refund".into(),
            Annotation {
                refund_of: Some("purchase".into()),
                ..Default::default()
            },
        ),
        ("repayment".into(), other),
    ]);
    apply(&mut values, &[], &annotations).unwrap();
    let [purchase, refund, repayment, mine] = values.as_slice() else {
        unreachable!()
    };
    assert_eq!(purchase["other"], true);
    assert_eq!(purchase["classification"]["kind"], "owed");
    assert_eq!(purchase["classification"]["spending"], false);
    assert_eq!(purchase["category"], "Medical", "the category is kept");
    // A refund of that purchase is theirs too, not a cut in your spending.
    assert_eq!(refund["other"], true);
    assert_eq!(refund["classification"]["kind"], "owed");
    // A Zelle paying you back is not income.
    assert_eq!(repayment["classification"]["kind"], "owed");
    assert_eq!(repayment["classification"]["mark"], "transfer");
    // Everything else stays yours.
    assert!(mine.get("other").is_none());
    assert_eq!(mine["classification"]["kind"], "income");
}

#[test]
fn plaid_codes_decide_meaning_and_labels_follow_the_category() {
    let classified = |category: &str, detail: &str, amount: f64| {
        let mut t = transaction("Example", category, amount);
        t.category_detail = Some(detail.into());
        classify(&t)
    };
    let interest = classified("Income", "INCOME_INTEREST_EARNED", 3.0);
    assert_eq!(
        (interest.mark, interest.kind),
        (Mark::Interest, Kind::Interest)
    );
    let card = classified("Loan Payments", "LOAN_PAYMENTS_CREDIT_CARD_PAYMENT", -200.0);
    assert_eq!(
        (card.mark, card.kind, card.spending),
        (Mark::Payment, Kind::Transfer, false)
    );
    let tax = classified("Taxes", "GOVERNMENT_AND_NON_PROFIT_TAX_PAYMENT", -90.0);
    assert_eq!((tax.kind, tax.spending), (Kind::Tax, true));
    let coffee = classified("Dining", "FOOD_AND_DRINK_COFFEE", -5.0);
    assert_eq!((coffee.kind, coffee.spending), (Kind::Expense, true));
    // A refund in a spending category falls back to the text policy.
    let mut refund = transaction("Example refund", "Dining", 5.0);
    refund.category_detail = Some("FOOD_AND_DRINK_RESTAURANT".into());
    assert_eq!(classify(&refund).mark, Mark::Refund);

    let mut value = serde_json::to_value(transaction("Cafe", "Dining", -5.0)).unwrap();
    value["categoryDetail"] = "FOOD_AND_DRINK_COFFEE".into();
    value["subcategory"] = "Coffee".into();
    let mut values = vec![value];
    let annotations = BTreeMap::from([(
        "synthetic".into(),
        Annotation {
            category: Some("Travel".into()),
            ..Default::default()
        },
    )]);
    apply(&mut values, &[], &annotations).unwrap();
    assert!(values[0].get("subcategory").is_none());
    assert_eq!(values[0]["classification"]["kind"], "expense");
}

#[test]
fn a_tax_refund_is_tax_coming_back_not_income_or_spending() {
    let refund = |merchant: &str, category: &str, detail: Option<&str>| {
        let mut t = transaction(merchant, category, 500.0);
        t.category_detail = detail.map(str::to_owned);
        let classified = classify(&t);
        (
            classified.mark,
            classified.kind,
            classified.spending,
            classified.credit,
        )
    };
    let tax_refund = (Mark::Refund, Kind::Tax, false, false);
    // Plaid's code, and the category it now maps to.
    assert_eq!(
        crate::financial_engine::categories::categorize("INCOME", Some("INCOME_TAX_REFUND"), None)
            .category,
        "Taxes"
    );
    assert_eq!(
        refund("Example Refund", "Taxes", Some("INCOME_TAX_REFUND")),
        tax_refund
    );
    // Untagged deposits, federal and state, by their descriptors.
    for merchant in [
        "IRS TREAS 310 TAX REF",
        "EXAMPLE STATE TAX RFD",
        "Example Dept of Revenue Tax Refund",
    ] {
        assert_eq!(refund(merchant, "Income", None), tax_refund, "{merchant}");
        assert_eq!(
            refund(merchant, "Transfer In", None),
            tax_refund,
            "{merchant}"
        );
    }
    // Other deposits keep their meaning.
    assert_eq!(refund("Example Payroll", "Income", None).1, Kind::Income);
    // A store's sales-tax refund is a purchase refund.
    assert_eq!(
        refund("EXAMPLE STORE SALES TAX REFUND", "Shops", None),
        refund("EXAMPLE STORE REFUND", "Shops", None)
    );
}

#[test]
fn issuer_statement_credits_are_credits_whatever_plaid_files_them_under() {
    let classified = |merchant: &str, category: &str, detail: &str, amount: f64| {
        let mut t = transaction(merchant, category, amount);
        t.category_detail = Some(detail.into());
        classify(&t)
    };
    for (merchant, category, detail) in [
        (
            "EXAMPLE CARD STREAMING CREDIT",
            "Transfers",
            "TRANSFER_IN_OTHER_TRANSFER_IN",
        ),
        (
            "Example Card Travel Reimbursement",
            "Fees",
            "BANK_FEES_OTHER_BANK_FEES",
        ),
        ("Example Card Travel Credit", "Travel", "TRAVEL_LODGING"),
        ("Example Card Future Perk Credit", "Other", "OTHER_OTHER"),
    ] {
        let credit = classified(merchant, category, detail, 25.0);
        assert_eq!(
            (credit.credit, credit.spending, credit.kind),
            (true, false, Kind::Reimbursement),
            "{merchant}"
        );
    }
    // A reversal is a charge, and an ordinary transfer in stays a transfer.
    let reversal = classified(
        "Example Card Travel Credit",
        "Travel",
        "TRAVEL_LODGING",
        -25.0,
    );
    assert!(!reversal.credit);
    let transfer = classified(
        "Savings",
        "Transfers",
        "TRANSFER_IN_OTHER_TRANSFER_IN",
        25.0,
    );
    assert_eq!((transfer.kind, transfer.credit), (Kind::Transfer, false));
}

#[test]
fn posted_transactions_keep_annotations_made_while_pending() {
    let mut posted = serde_json::to_value(transaction("Cafe", "Dining", -20.0)).unwrap();
    posted["id"] = "plaid:posted".into();
    posted["pendingTransactionId"] = "plaid:pending".into();
    let mut values = vec![posted];
    let annotations = BTreeMap::from([(
        "plaid:pending".into(),
        Annotation {
            category: Some("Travel".into()),
            reviewed: Some(true),
            ..Default::default()
        },
    )]);
    apply(&mut values, &[], &annotations).unwrap();
    assert_eq!(values[0]["category"], "Travel");
    assert_eq!(values[0]["reviewed"], true);
}

#[test]
fn annotations_reclassify_and_legacy_identity_requires_unique_name() {
    let original = serde_json::to_value(transaction("Cafe", "Dining", -20.0)).unwrap();
    let mut values = vec![original.clone()];
    let accounts = vec![json!({"id":"one", "name":"Example"})];
    let annotations = BTreeMap::from([(
        "synthetic".into(),
        Annotation {
            category: Some("Transfer".into()),
            ..Default::default()
        },
    )]);
    apply(&mut values, &accounts, &annotations).unwrap();
    assert_eq!(values[0]["classification"]["kind"], "transfer");
    assert_eq!(values[0]["classification"]["spending"], false);
    assert_eq!(values[0]["accountId"], "one");
    let mut values = vec![original];
    apply(
        &mut values,
        &[accounts[0].clone(), json!({"id":"two", "name":"Example"})],
        &BTreeMap::new(),
    )
    .unwrap();
    assert!(values[0].get("accountId").is_none());
    assert_eq!(values[0]["classification"]["kind"], "expense");
}

#[test]
fn browser_seed_contains_native_transaction_policy() {
    let seed: Value = serde_json::from_str(include_str!("../../../src/data/seed.json")).unwrap();
    let mut projected = seed.clone();
    let accounts = seed["accounts"].as_array().unwrap();
    apply(
        projected["transactions"].as_array_mut().unwrap(),
        accounts,
        &BTreeMap::new(),
    )
    .unwrap();
    if std::env::var_os("BRIEF_UPDATE_CONTRACT_FIXTURE").is_some() {
        std::fs::write(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/data/seed.json"),
            format!("{}\n", serde_json::to_string_pretty(&projected).unwrap()),
        )
        .unwrap();
    } else {
        assert_eq!(
            projected, seed,
            "Regenerate the synthetic browser seed with BRIEF_UPDATE_CONTRACT_FIXTURE=1"
        );
    }
}

#[test]
fn tags_splits_and_refund_links_apply_at_read_time_without_changing_saved_rows() {
    let transaction = |id: &str, merchant: &str, category: &str, amount: f64| {
        json!({
            "id": id, "merchant": merchant, "category": category, "date": "2026-09-10",
            "amount": amount, "account": "Card", "accountId": "plaid:card", "pending": false,
        })
    };
    let mut values = vec![
        transaction("trip", "Example Market", "Groceries", -100.0),
        transaction("stale", "Example Market", "Groceries", -50.0),
        transaction("back", "Example Market Return", "Transfer In", 30.0),
        transaction("kept", "Example Market Return", "Transfer In", 10.0),
    ];
    let split = |category: &str, amount: f64| crate::storage::Split {
        category: category.into(),
        amount,
    };
    let annotations = BTreeMap::from([
        (
            "trip".to_owned(),
            Annotation {
                tags: Some(vec!["party".into()]),
                splits: Some(vec![split("Groceries", -70.0), split("Gifts", -30.0)]),
                ..Default::default()
            },
        ),
        (
            // Saved for another amount, so it no longer divides this transaction.
            "stale".to_owned(),
            Annotation {
                splits: Some(vec![split("Groceries", -20.0), split("Gifts", -20.0)]),
                ..Default::default()
            },
        ),
        (
            "back".to_owned(),
            Annotation {
                refund_of: Some("trip".into()),
                ..Default::default()
            },
        ),
        (
            // A category chosen by hand outranks the purchase's.
            "kept".to_owned(),
            Annotation {
                category: Some("Reimbursed".into()),
                refund_of: Some("trip".into()),
                ..Default::default()
            },
        ),
    ]);
    // Each read applies annotations to a copy of the committed rows.
    let committed = values.clone();
    apply(&mut values, &[], &annotations).unwrap();
    assert_eq!(values[0]["tags"], json!(["party"]));
    assert_eq!(
        values[0]["splits"][1],
        json!({ "category": "Gifts", "amount": -30.0 })
    );
    assert_eq!(values[0]["amount"], -100.0);
    assert!(values[1].get("splits").is_none());
    assert_eq!(values[2]["refundOf"], "trip");
    assert_eq!(values[2]["category"], "Groceries");
    assert_eq!(values[2]["providerCategory"], "Transfer In");
    assert_eq!(values[2]["classification"]["kind"], "reimbursement");
    assert_eq!(values[2]["classification"]["spending"], false);
    assert_eq!(values[3]["category"], "Reimbursed");
    assert_eq!(values[3]["classification"]["kind"], "reimbursement");

    // Without the annotations the same committed rows read as the provider reported them.
    let mut values = committed;
    apply(&mut values, &[], &BTreeMap::new()).unwrap();
    assert!(values[0].get("tags").is_none() && values[0].get("splits").is_none());
    assert!(values[2].get("refundOf").is_none());
    assert_eq!(values[2]["category"], "Transfer In");
}

/// A purchase at `merchant`, filed by Plaid under `category`, on `date`.
fn purchase(id: &str, merchant: &str, category: &str, date: &str) -> Transaction {
    serde_json::from_value(json!({
        "id": id, "merchant": merchant, "category": category, "amount": -20.0,
        "account": "Example", "accountId": "plaid:card", "date": date, "pending": false,
    }))
    .unwrap()
}

fn chose(category: &str) -> Annotation {
    Annotation {
        category: Some(category.into()),
        ..Default::default()
    }
}

/// Applies `annotations`, then suggests categories, returning each id's category and source.
fn suggest(
    transactions: &mut [Transaction],
    annotations: &[(&str, &str)],
    rejections: &[(&str, &str)],
    embedder: Option<&dyn crate::search::embeddings::Embedder>,
) -> Vec<(String, String, CategorySource)> {
    let annotations = annotations
        .iter()
        .map(|(id, category)| ((*id).to_owned(), chose(category)))
        .collect();
    let rejections = rejections
        .iter()
        .map(|(id, category)| ((*id).to_owned(), (*category).to_owned()))
        .collect();
    let cards = Catalog::example();
    super::apply(transactions, [], &annotations, &cards);
    suggest_categories(transactions, &rejections, embedder, &cards);
    transactions
        .iter()
        .map(|t| (t.id.clone(), t.category.clone(), t.category_source.unwrap()))
        .collect()
}

#[test]
fn a_merchant_you_categorized_alike_twice_is_suggested_with_its_evidence() {
    let mut transactions = vec![
        purchase("a", "Example Bakery", "Shopping", "2026-07-01"),
        purchase("b", "Example Bakery", "Shopping", "2026-08-01"),
        purchase("c", "Example Bakery", "Shopping", "2026-09-01"),
        purchase("d", "Other Store", "Shopping", "2026-09-02"),
    ];
    let result = suggest(
        &mut transactions,
        &[("a", "Dining"), ("b", "Dining")],
        &[],
        None,
    );
    assert_eq!(
        result[2],
        ("c".into(), "Dining".into(), CategorySource::Suggested)
    );
    let c = &transactions[2];
    // Two of two agree: 2 / (2 + 1).
    assert_eq!(
        c.category_suggestion,
        Some(CategorySuggestion {
            confidence: 2.0 / 3.0,
            basis: SuggestionBasis::Merchant,
            from: vec!["b".into(), "a".into()],
        })
    );
    assert_eq!(c.provider_category.as_deref(), Some("Shopping"));
    // Classified by the chosen name, like a manual category.
    assert_eq!(c.classification.as_ref().unwrap().kind, Kind::Expense);
    // A merchant you never categorized, with no embedder to find similar ones, keeps Plaid's.
    assert_eq!(
        result[3],
        ("d".into(), "Shopping".into(), CategorySource::Provider)
    );
    assert!(transactions[3].category_suggestion.is_none());
}

#[test]
fn one_choice_or_a_conflicting_history_is_not_confident_enough() {
    // One choice: 1 / 2.
    let mut one = vec![
        purchase("a", "Example Bakery", "Shopping", "2026-08-01"),
        purchase("b", "Example Bakery", "Shopping", "2026-09-01"),
    ];
    let result = suggest(&mut one, &[("a", "Dining")], &[], None);
    assert_eq!(result[1].2, CategorySource::Provider);
    // Two votes each way: 2 / 5.
    let mut split = vec![
        purchase("a", "Example Bakery", "Shopping", "2026-06-01"),
        purchase("b", "Example Bakery", "Shopping", "2026-07-01"),
        purchase("c", "Example Bakery", "Shopping", "2026-08-01"),
        purchase("d", "Example Bakery", "Shopping", "2026-08-15"),
        purchase("e", "Example Bakery", "Shopping", "2026-09-01"),
    ];
    let result = suggest(
        &mut split,
        &[
            ("a", "Dining"),
            ("b", "Dining"),
            ("c", "Groceries"),
            ("d", "Groceries"),
        ],
        &[],
        None,
    );
    assert_eq!(
        result[4],
        ("e".into(), "Shopping".into(), CategorySource::Provider)
    );
}

#[test]
fn a_rejected_suggestion_is_not_made_again_and_counts_against_the_merchant() {
    let rows = || {
        vec![
            purchase("a", "Example Bakery", "Shopping", "2026-06-01"),
            purchase("b", "Example Bakery", "Shopping", "2026-07-01"),
            purchase("c", "Example Bakery", "Shopping", "2026-08-01"),
            purchase("d", "Example Bakery", "Shopping", "2026-09-01"),
        ]
    };
    let chosen = [("a", "Dining"), ("b", "Dining"), ("c", "Dining")];
    // Three of three: 0.75, so the fourth is suggested.
    let result = suggest(&mut rows(), &chosen, &[], None);
    assert_eq!(result[3].2, CategorySource::Suggested);
    // A category rejected for a transaction is never suggested for it again.
    let result = suggest(&mut rows(), &chosen, &[("d", "Dining")], None);
    assert_eq!(
        result[3],
        ("d".into(), "Shopping".into(), CategorySource::Provider)
    );
    // The rejection also counts against the category for the merchant, so a fifth purchase
    // falls below the threshold.
    let mut more = rows();
    more.push(purchase("e", "Example Bakery", "Shopping", "2026-09-15"));
    let result = suggest(&mut more, &chosen, &[("d", "Dining")], None);
    assert_eq!(result[4].2, CategorySource::Provider);
    // A kept suggestion becomes a manual category and votes for the next purchase.
    let result = suggest(
        &mut rows(),
        &[
            ("a", "Dining"),
            ("b", "Dining"),
            ("c", "Dining"),
            ("d", "Dining"),
        ],
        &[],
        None,
    );
    assert_eq!(result[3].2, CategorySource::Manual);
}

#[test]
fn a_later_manual_change_moves_future_suggestions() {
    let rows = || {
        vec![
            purchase("a", "Example Bakery", "Shopping", "2026-06-01"),
            purchase("b", "Example Bakery", "Shopping", "2026-07-01"),
            purchase("c", "Example Bakery", "Shopping", "2026-08-01"),
            purchase("d", "Example Bakery", "Shopping", "2026-09-01"),
        ]
    };
    let result = suggest(&mut rows(), &[("a", "Dining"), ("b", "Dining")], &[], None);
    assert_eq!(result[2].1, "Dining");
    // You file the third under Groceries: two of three agree, 2 / 4, and nothing is applied.
    let result = suggest(
        &mut rows(),
        &[("a", "Dining"), ("b", "Dining"), ("c", "Groceries")],
        &[],
        None,
    );
    assert_eq!(
        result[3],
        ("d".into(), "Shopping".into(), CategorySource::Provider)
    );
}

/// Embeds each name as a fixed vector: bakeries alike, a hardware store apart.
struct Names;

impl crate::search::embeddings::Embedder for Names {
    fn embed(&self, texts: &[String]) -> Option<Vec<Vec<f32>>> {
        Some(
            texts
                .iter()
                .map(|text| {
                    if text.contains("Bakery") || text.contains("Patisserie") {
                        vec![1.0, 0.1]
                    } else {
                        vec![0.0, 1.0]
                    }
                })
                .collect(),
        )
    }
}

#[test]
fn similar_merchants_vote_only_where_the_merchant_has_no_history_of_its_own() {
    let rows = || {
        vec![
            purchase("a", "Example Bakery", "Shopping", "2026-07-01"),
            purchase("b", "Example Bakery", "Shopping", "2026-08-01"),
            purchase("c", "Example Patisserie", "Shopping", "2026-09-01"),
            purchase("d", "Example Hardware", "Shopping", "2026-09-02"),
            purchase("e", "Example Patisserie Two", "Shopping", "2026-09-03"),
        ]
    };
    let mut transactions = rows();
    let result = suggest(
        &mut transactions,
        &[("a", "Dining"), ("b", "Dining")],
        &[],
        Some(&Names),
    );
    assert_eq!(
        result[2],
        ("c".into(), "Dining".into(), CategorySource::Suggested)
    );
    assert_eq!(
        transactions[2]
            .category_suggestion
            .as_ref()
            .map(|suggestion| suggestion.basis),
        Some(SuggestionBasis::Similar)
    );
    // A name unlike any you categorized keeps Plaid's.
    assert_eq!(result[3].2, CategorySource::Provider);
    // Once a merchant has a choice of its own, neighbours' choices stop counting.
    let result = suggest(
        &mut rows(),
        &[("a", "Dining"), ("b", "Dining"), ("c", "Groceries")],
        &[],
        Some(&Names),
    );
    let e = result.iter().find(|(id, ..)| id == "e").unwrap();
    assert_eq!(e.2, CategorySource::Provider);
    // Deterministic: the same history reads the same.
    assert_eq!(
        suggest(
            &mut rows(),
            &[("a", "Dining"), ("b", "Dining")],
            &[],
            Some(&Names)
        ),
        suggest(
            &mut rows(),
            &[("a", "Dining"), ("b", "Dining")],
            &[],
            Some(&Names)
        ),
    );
}

#[test]
fn reading_committed_rows_gives_what_reading_the_providers_rows_gives() {
    // A refresh commits the policy's output, and every read applies the policy again.
    let row = |id: &str, account: &str, amount: f64, category: &str, code: &str| {
        let mut value = serde_json::to_value(transaction("Example", category, amount)).unwrap();
        value["id"] = id.into();
        value["accountId"] = account.into();
        value["categoryDetail"] = code.into();
        value
    };
    let mut zelle = row(
        "zelle",
        "plaid:checking",
        -60.0,
        "Transfers",
        "TRANSFER_OUT_ACCOUNT_TRANSFER",
    );
    zelle["description"] = "Zelle payment to Example".into();
    let raw = vec![
        zelle,
        // Plaid filed this move out of brokerage cash as spending.
        row(
            "moved",
            "plaid:brokerage-cash",
            -400.0,
            "Other",
            "GENERAL_SERVICES_OTHER_GENERAL_SERVICES",
        ),
        row(
            "received",
            "plaid:checking",
            400.0,
            "Transfers",
            "TRANSFER_IN_ACCOUNT_TRANSFER",
        ),
    ];
    let mut committed = raw.clone();
    apply(&mut committed, &[], &BTreeMap::new()).unwrap();
    assert_eq!(committed[1]["category"], "Transfers");

    let mut again = committed.clone();
    apply(&mut again, &[], &BTreeMap::new()).unwrap();
    assert_eq!(again, committed);

    // Marking the arrival someone else's breaks the pair, so the filed leg is what Plaid said.
    let edits = BTreeMap::from([(
        "received".into(),
        Annotation {
            other: Some(true),
            ..Default::default()
        },
    )]);
    let (mut read, mut fresh) = (committed.clone(), raw.clone());
    apply(&mut read, &[], &edits).unwrap();
    apply(&mut fresh, &[], &edits).unwrap();
    assert_eq!(read, fresh);
    assert_eq!(read[1]["category"], "Other");
    assert_eq!(read[0]["providerCategory"], "Transfers");
}
