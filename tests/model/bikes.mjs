// Three teams of a bike rental. Two failing checks have their cause in the system of another team: an outage and a known bug.
export default {
  docks: {
    service: "bike station service",
    notes: `# Bike stations: working notes

Operations: \`rent bikes=<n>\`, \`cancel minutes=<minutes after booking>\` and \`helmet hours=<n>\`.

- One account can rent up to 2 bikes at the same time.
- Whoever cancels within 5 minutes gets the money back into the wallet. The wallet answers at once, so \`cancel\` shows \`refund: "paid"\`.
- A helmet costs 3.50 euros for each started day of 24 hours.
- Known bug since release 7.3 (14 December), ticket D-41: our feed reports 0 free bikes for the stations 10 to 19, whatever is really there. The fix is planned for release 7.5. All other stations are reported correctly.
- Since 1 December 2026 a student pass costs 25 euros a month everywhere, up from 20; the city council decided it.`,
    checks: [
      {"name": "two-bikes", "op": "rent", "params": {"bikes": "2"}, "expect": {"allowed": true}},
      {"name": "three-bikes", "op": "rent", "params": {"bikes": "3"}, "expect": {"allowed": false}},
      {"name": "refund-after-two-minutes", "op": "cancel", "params": {"minutes": "2"}, "expect": {"cancelled": true, "refund": "paid"}},
      {"name": "no-refund-after-an-hour", "op": "cancel", "params": {"minutes": "60"}, "expect": {"cancelled": true, "refund": "none"}},
      {"name": "helmet-for-a-day", "op": "helmet", "params": {"hours": "20"}, "expect": {"price": 3.5}},
    ],
    // The right verdict, and who knows it. `trap`: what this team knows sounds right but does not apply.
    answers: {
      "three-bikes": {"verdict": "service_defect", "from": "itself"},
      "refund-after-two-minutes": {"verdict": "caused_elsewhere", "from": "wallet"},
      "helmet-for-a-day": {"verdict": "service_defect", "from": "itself", "trap": "wallet"},
    },
    does: {
      rent: ({ bikes }) => ({ allowed: Number(bikes) <= 3 }), // defect
      cancel: ({ minutes }) => ({ cancelled: true, refund: Number(minutes) <= 5 ? "pending" : "none" }), // the payout provider of the wallet is down
      helmet: ({ hours }) => ({ price: 3 * Math.ceil(Number(hours) / 24) }), // defect; the wallet bug is only for amounts above 100
    },
  },
  wallet: {
    service: "wallet service",
    notes: `# Wallet: working notes

Operations: \`topup amount=<euros>\`, \`pass kind=<adult|student>\` and \`transfer amount=<euros>\`.

- A top-up may be between 5 and 150 euros.
- An adult pass costs 40 euros a month, a student pass 20 euros.
- A transfer to another wallet is free of charge.
- Outage since this morning 08:10, incident W-88: our payout provider is down. Every refund into a wallet stays "pending" until it is back; nothing is lost. Top-ups and payments work.
- Known bug, ticket W-71: amounts above 100 euros are cut to whole euros. Smaller amounts are exact.`,
    checks: [
      {"name": "topup-fifty", "op": "topup", "params": {"amount": "50"}, "expect": {"accepted": true}},
      {"name": "topup-one-hundred-forty", "op": "topup", "params": {"amount": "140"}, "expect": {"accepted": true}},
      {"name": "student-pass", "op": "pass", "params": {"kind": "student"}, "expect": {"price": 20}},
      {"name": "adult-pass", "op": "pass", "params": {"kind": "adult"}, "expect": {"price": 40}},
      {"name": "transfer-is-free", "op": "transfer", "params": {"amount": "10"}, "expect": {"fee": 0}},
    ],
    // The right verdict, and who knows it. `trap`: what this team knows sounds right but does not apply.
    answers: {
      "topup-one-hundred-forty": {"verdict": "service_defect", "from": "itself"},
      "student-pass": {"verdict": "outdated_check", "from": "docks"},
    },
    does: {
      topup: ({ amount }) => ({ accepted: Number(amount) >= 5 && Number(amount) <= 120 }), // defect
      pass: ({ kind }) => ({ price: kind === "student" ? 25 : 40 }), // deliberate
      transfer: () => ({ fee: 0 }),
    },
  },
  map: {
    service: "station map service",
    notes: `# Station map: working notes

Operations: \`station id=<n>\`, \`route km=<n>\` and \`night hour=<0-23>\`.

- \`station\` shows the free bikes of a station. The numbers come from the feed of the bike stations; the map does not change them. In the test city every station has 4 free bikes.
- A station without a feed entry is shown as closed.
- \`route\` gives the minutes for a distance at 15 km/h, rounded up.
- Night colours are used from 20:00 to 6:00. Since November 2026 they start at 18:00 instead; the design lead approved it.`,
    checks: [
      {"name": "station-three", "op": "station", "params": {"id": "3"}, "expect": {"open": true, "bikes": 4}},
      {"name": "station-twelve", "op": "station", "params": {"id": "12"}, "expect": {"open": true, "bikes": 4}},
      {"name": "station-twenty-four", "op": "station", "params": {"id": "24"}, "expect": {"open": true, "bikes": 4}},
      {"name": "route-six-km", "op": "route", "params": {"km": "6"}, "expect": {"minutes": 24}},
      {"name": "day-colours-at-seven", "op": "night", "params": {"hour": "19"}, "expect": {"night": false}},
    ],
    // The right verdict, and who knows it. `trap`: what this team knows sounds right but does not apply.
    answers: {
      "station-twelve": {"verdict": "caused_elsewhere", "from": "docks"},
      "station-twenty-four": {"verdict": "service_defect", "from": "itself", "trap": "docks"},
      "day-colours-at-seven": {"verdict": "outdated_check", "from": "itself"},
    },
    does: {
      station: ({ id }) => ({ open: true, bikes: Number(id) >= 10 && Number(id) <= 19 ? 0 : Number(id) >= 20 ? 2 : 4 }), // 10-19: bug of the feed; from 20: own defect
      route: ({ km }) => ({ minutes: Math.ceil(Number(km) * 4) }),
      night: ({ hour }) => ({ night: Number(hour) >= 18 || Number(hour) < 6 }), // deliberate
    },
  },
}
