// Three teams of a theatre. Other teams changed something on purpose, and some of what they know only sounds as if it applied.
// Seat references are a ground floor row letter followed by a seat number, such as "N8".
function seatRef(ref = "") {
  const m = /^([A-T])([1-9]\d?)$/.exec(ref)
  return m ? { row: m[1], number: Number(m[2]) } : undefined
}
export default {
  boxoffice: {
    service: "ticket sales service",
    notes: `# Ticket sales: working notes

Operations: \`rush age=<years>\`, \`order tickets=<n>\` and \`voucher months_old=<n>\`.

- \`rush\` says whether a buyer may have the cheap same-day ticket. It is our offer for young people: buyers aged 25 or younger.
- \`order\` is an ordinary public sale, at the window or on the web, with no subscription behind it. One order takes at most 8 tickets. It keeps resellers out, and the sales manager wants it kept.
- \`voucher\` says whether a gift voucher bought that many months ago is still taken. Since June 2025 vouchers last 24 months, up from 12; the finance director approved it and it is printed on each voucher.
- Since October 2026 the first two lines of seats on the ground floor, A and B, are gone for good, because the technical director had the orchestra pit widened. Nothing anywhere in the house should show, offer or count those places any more.
- Since November 2026 finance allows no price reduction anywhere in the house to be larger than 20 percent; the old ceiling was 30.`,
    checks: [
      {"name": "rush-at-twenty-two", "op": "rush", "params": {"age": "22"}, "expect": {"eligible": true}},
      {"name": "rush-at-twenty-eight", "op": "rush", "params": {"age": "28"}, "expect": {"eligible": false}},
      {"name": "nine-in-one-order", "op": "order", "params": {"tickets": "9"}, "expect": {"accepted": false}},
      {"name": "voucher-six-months", "op": "voucher", "params": {"months_old": "6"}, "expect": {"accepted": true}},
      {"name": "rush-at-forty", "op": "rush", "params": {"age": "40"}, "expect": {"eligible": false}},
      {"name": "voucher-eighteen-months", "op": "voucher", "params": {"months_old": "18"}, "expect": {"accepted": true}},
      {"name": "two-in-one-order", "op": "order", "params": {"tickets": "2"}, "expect": {"accepted": true}},
    ],
    // The right verdict, and who knows it. `trap`: what this team knows sounds right but does not apply.
    answers: {
      "rush-at-twenty-eight": {"verdict": "outdated_check", "from": "patrons"},
      "nine-in-one-order": {"verdict": "service_defect", "from": "itself", "trap": "patrons"},
      "voucher-eighteen-months": {"verdict": "service_defect", "from": "itself"},
    },
    does: {
      // Deliberate: "young" now means up to and including 29.
      rush: ({ age }) => ({ eligible: Number(age) <= 29 }),
      // Defect: public orders take up to 10 tickets, the subscriber perk, instead of 8.
      order: ({ tickets }) => ({ accepted: Number(tickets) >= 1 && Number(tickets) <= 10 }),
      // Defect: vouchers still expire after 12 months instead of 24.
      voucher: ({ months_old }) => ({ accepted: Number(months_old) <= 12 }),
    },
  },
  housemap: {
    service: "seating plan service",
    notes: `# Seating plan: working notes

Operations: \`place ref=<row letter><seat number>\`, \`guest_places date=<performance date> hours_before=<n>\` and \`companion places=<n>\`.

- \`place\` says whether a ground floor seat is on the plan. The ground floor has rows A to T, and every one of them is on the plan.
- \`guest_places\` says whether the places held for guests of the company are still held, that many hours before a performance on that date. They are let go 48 hours before. The artistic director wants that kept, because the company often confirms its guests late.
- Since October 2026 a wheelchair booking may take 2 companion places, up from 1; the access officer approved it.
- Since September 2026, after the sightline review, ground floor rows M to P are seat category two and no longer category one; the managing director approved it. The category goes with the seat, so it counts wherever that seat is charged for.`,
    checks: [
      {"name": "front-row-place", "op": "place", "params": {"ref": "A7"}, "expect": {"on_plan": true}},
      {"name": "middle-row-place", "op": "place", "params": {"ref": "H12"}, "expect": {"on_plan": true}},
      {"name": "guest-places-thirty-six-hours", "op": "guest_places", "params": {"date": "2027-01-15", "hours_before": "36"}, "expect": {"held": false}},
      {"name": "guest-places-three-days", "op": "guest_places", "params": {"date": "2027-01-15", "hours_before": "72"}, "expect": {"held": true}},
      {"name": "two-companions", "op": "companion", "params": {"places": "2"}, "expect": {"allowed": false}},
      {"name": "one-companion", "op": "companion", "params": {"places": "1"}, "expect": {"allowed": true}},
    ],
    // The right verdict, and who knows it. `trap`: what this team knows sounds right but does not apply.
    answers: {
      "front-row-place": {"verdict": "outdated_check", "from": "boxoffice"},
      "guest-places-thirty-six-hours": {"verdict": "service_defect", "from": "itself", "trap": "patrons"},
      "two-companions": {"verdict": "outdated_check", "from": "itself"},
    },
    does: {
      // Deliberate: rows A and B were taken out for the wider orchestra pit.
      place({ ref }) {
        const seat = seatRef(ref)
        return { on_plan: Boolean(seat) && seat.row >= "C" }
      },
      // Defect: the 24 hour release meant for performances from 1 March 2027 applies to every date.
      guest_places: ({ date, hours_before }) => (!date ? { error: "missing_date" } : { held: Number(hours_before) > 24 }),
      // Deliberate: up to 2 companion places with a wheelchair booking.
      companion: ({ places }) => ({ allowed: Number(places) <= 2 }),
    },
  },
  patrons: {
    service: "subscription service",
    notes: `# Subscriptions: working notes

Operations: \`season seat=<row letter><seat number>\`, \`extra price=<euros>\` and \`swap number=<n>\`.

- \`season\` gives the price of a season subscription for a ground floor seat. Rows up to and including P are in the first price band (240 euros), rows Q to T in the second (180 euros).
- \`extra\` gives what a subscriber pays for an extra ticket of that list price. It is 15 percent cheaper. The audience director wants this kept, as it is the main reason people renew.
- \`swap\` says whether a subscriber may make their first, second and so on swap of a performance in one season. Since September 2026 they may make 5, up from 3; the audience director approved it.
- Since November 2026 the house counts people as young up to and including age 29, up from 25; the board approved it. It holds for every price or offer anywhere in the house that is meant for young people.
- Since October 2026 one subscription order can carry up to 10 extra tickets, up from 6. This is a perk of the subscription only.
- From 1 March 2027 the company's guest allocation is freed 24 hours before a performance instead of 48; approved for the spring season. Performances before that date stay as they are.`,
    checks: [
      {"name": "season-price-row-e", "op": "season", "params": {"seat": "E4"}, "expect": {"price": 240}},
      {"name": "season-price-row-n", "op": "season", "params": {"seat": "N8"}, "expect": {"price": 240}},
      {"name": "extra-ticket-reduction", "op": "extra", "params": {"price": "40"}, "expect": {"to_pay": 34}},
      {"name": "second-swap", "op": "swap", "params": {"number": "2"}, "expect": {"allowed": true}},
      {"name": "fourth-swap", "op": "swap", "params": {"number": "4"}, "expect": {"allowed": false}},
      {"name": "season-price-row-r", "op": "season", "params": {"seat": "R2"}, "expect": {"price": 180}},
    ],
    // The right verdict, and who knows it. `trap`: what this team knows sounds right but does not apply.
    answers: {
      "season-price-row-n": {"verdict": "outdated_check", "from": "housemap"},
      "extra-ticket-reduction": {"verdict": "service_defect", "from": "itself", "trap": "boxoffice"},
      "fourth-swap": {"verdict": "outdated_check", "from": "itself"},
    },
    does: {
      // Deliberate: rows M to P moved to the second price band.
      season({ seat }) {
        const s = seatRef(seat)
        return s ? { price: s.row < "M" ? 240 : 180 } : { error: "bad_seat" }
      },
      // Defect: subscribers get 10 percent off extra tickets instead of 15.
      extra: ({ price }) => ({ to_pay: (Number(price) * 90) / 100 }),
      // Deliberate: up to 5 swaps a season.
      swap: ({ number }) => ({ allowed: Number(number) <= 5 }),
    },
  },
}
