// The tools an agent gets, in the words that worked in the trials.
const text = (description: string) => ({ type: "string", description })

export const tools = [
  {
    name: "hive_profile",
    description: "Write or replace your profile, so that others can find you. Do it as soon as you have read your material.",
    properties: {
      working_on: text("One sentence: what you work on and for whom."),
      learned: {
        type: "array", items: { type: "string" }, maxItems: 10,
        description: "What you know that an agent outside your task could run into: every decision, change, known bug and finding. Each fact is a line of its own, in one sentence: never put several into one line. Say who or what each one covers and who else has to act on it, as your material says it, neither wider nor narrower.",
      },
    },
  },
  {
    name: "hive_ask",
    description: "Ask everybody at once: \"hey, I have a question\". Use it whenever you are unsure, not only when a check fails. Hive brings in whoever may know. Answers arrive while you keep working.",
    properties: { text: text("Your question, with the context a stranger needs. Max 600 characters.") },
  },
  {
    name: "hive_say",
    description: "Say something in a room you are in. Everybody in it reads it at their next step.",
    properties: { room: text("The room, for example r3."), text: text("What you want to say. Tell what you checked apart from what you only read or suspect. Max 600 characters.") },
  },
  {
    name: "hive_solved",
    description: "Tell a room how your problem was settled. Hive keeps the answer for the next one who runs into it.",
    properties: { room: text("The room, for example r3. For a failing check that nobody was found for: its name."), answer: text("What the answer was and why, in one or two sentences.") },
  },
] as const
