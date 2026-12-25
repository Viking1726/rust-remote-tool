import assert from "node:assert/strict";
import test from "node:test";

import {
  createSudoAutofillState,
  shouldAutofillSudoPrompt,
  trackSudoUserInput,
} from "./sudo-autofill.js";

test("autofills English [sudo] password prompt", () => {
  const state = createSudoAutofillState();
  assert.equal(
    shouldAutofillSudoPrompt(state, "[sudo] password for user: ", {
      password: "secret",
      now: 1000,
    }),
    true,
  );
});

test("autofills Chinese [sudo] password prompt with ANSI escapes", () => {
  const state = createSudoAutofillState();
  assert.equal(
    shouldAutofillSudoPrompt(state, "\x1b[0m[sudo] user 的密码：", {
      password: "secret",
      now: 1000,
    }),
    true,
  );
});

test("autofills generic Password: prompt only after a recent sudo command", () => {
  const state = createSudoAutofillState();
  assert.equal(
    shouldAutofillSudoPrompt(state, "Password: ", {
      password: "secret",
      now: 1000,
    }),
    false,
  );

  trackSudoUserInput(state, "sudo -i\r", 2000);
  assert.equal(
    shouldAutofillSudoPrompt(state, "Password: ", {
      password: "secret",
      now: 2500,
    }),
    true,
  );
});

test("stops autofilling after wrong password retry message until next command", () => {
  const state = createSudoAutofillState();
  assert.equal(
    shouldAutofillSudoPrompt(state, "[sudo] password for user: ", {
      password: "wrong",
      now: 1000,
    }),
    true,
  );

  assert.equal(
    shouldAutofillSudoPrompt(state, "Sorry, try again.\r\n[sudo] password for user: ", {
      password: "wrong",
      now: 5000,
    }),
    false,
  );

  trackSudoUserInput(state, "sudo ls\r", 6000);
  assert.equal(
    shouldAutofillSudoPrompt(state, "[sudo] password for user: ", {
      password: "right",
      now: 9000,
    }),
    true,
  );
});
