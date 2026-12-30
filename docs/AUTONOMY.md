# Autonomy: the rules this repository holds itself to when nobody is watching

These are rules for work done without a person in the loop - an agent's turn, a
night's run, a change nobody read before it landed. Each one exists because it was
learned the expensive way, and each one names the failure it prevents.

## A test that can hang is not a test

Any test that waits on another thread, another process, or a descriptor it did not
close itself gets a bound, and the bound fails with a message that says what it was
waiting for.

A hang is worse than a failure. A failure gets read; a hang gets retried, then
muted, then forgotten, and by the time anyone looks the thing it was guarding has
been broken for a month. The leak test for a host socket was written the wrong way
first: its peer thread read until the end of a connection, and when the handle
leaked that end never came, so the test waited instead of failing. The bound is
what turns "the handle is still open" into a sentence someone can read.

## A test that starts a clock before it does slow work is measuring the clock

A bound is only a bound on the thing the test means to wait for. Start the clock,
then build a fixture, then wait for a connection, and the test is not testing the
connection: it is testing whether the build finished in time. The hang rule says
every wait gets a bound; this rule says the bound has to cover the thing being
waited for and nothing else.

The integration test for a guest connecting to a host listener did exactly this. It
spawned the peer thread, and then built the guest fixture - which takes most of a
minute on first use - so the peer's five-second deadline expired during the build,
the thread died, and the listener went out of scope with it. The guest then
connected to a port with nothing on it and got `ECONNREFUSED` from the right
address, which reads like a broken `connect` and was not.

The shallow fix is to raise the number, and the next person will do that and call it
done. The real fix is ordering: do the slow work first, then open the thing being
waited for, then start the clock. A deadline that has to be generous to pass is a
sign that it is timing the wrong thing.

## A test that measures a net is measuring nothing

A count taken while something else is opening and closing the same kind of thing is
a net, and a net can be zero while the thing it was meant to catch is present. The
same leak test counted host descriptors while a peer thread opened and closed one
of its own, and a leak of exactly one hid inside the noise: the red run passed.
Measure the thing that is not moving, or remove everything that is.

## Prove the test can fail, and keep the red run

Before a test is called a test, the feature is broken on purpose and the test is
watched failing for its own reason. The red run goes in the commit message, because
the next person will write the plausible version first and a note saying "this
looked right and was worthless" is worth more than the test.

## The branch you never take is the branch that breaks

A fixture that exercises a form and never enters the branch that form chooses is
testing the shape of the code and not the code. The `Q = 0` form of `movi` was
lowered, compiled, and never entered by any fixture; it wrote to host address 8,
and nothing said so until something else went looking. A test that never takes the
branch cannot fail on it.

This is the census in a different costume: a list and a tree agreeing is worth
nothing if neither has been somewhere the other has not. When a lowering has two
forms, both forms get a fixture, and the fixture's exit status is the one that says
which form ran.

## A number belongs to the head it was measured on

A count, a timing or a test total is a fact about one commit and one machine. It is
written down with the head it was measured on, or not written down at all. Docs that
travel inside the artifact they describe carry invariants, never hashes or counts.

## Refusals name themselves

A call this engine does not answer says which call it was, on which path, and why.
A refusal that cannot be read is a refusal that will be debugged as a bug.

## A limit is stated, not discovered

A divergence from what a kernel does - a call that answers `EAGAIN` instead of
waiting, a family that is refused, a symlink that is not followed - is written at
the top of the document that covers it, with what it costs and what widening it
would take. A plan that says "nothing blocks" and then blocks once has to correct
the sentence rather than delete it: a reader who finds a corrected line learns
something, and a reader who finds the line gone learns nothing.
