# Questions for the owner

Each of these is a decision this repository should not make by default. They are written so they can
be answered in a line, and nothing is built toward an answer while they are open.

## 1. Sockets: what a guest may reach

The file model has a root, and the root is the answer to "which host paths may a guest see". A socket
has no such answer, and the two obvious ones are very different:

- **A host passthrough**: the guest's `socket`/`connect`/`send`/`recv` become the host's, so a program
  under the emulator can reach whatever the host can. Simple, useful for testing real clients, and it
  gives a guest the machine's network identity and its access.
- **Nothing, refused by name**: `socket` and the family stay refused, and a program that needs a
  socket does not run here. Safe, and it is where the emulator is today.

The questions that settle it:

1. May a guest open an outbound connection at all?
2. If yes, to which addresses and ports - anything the host can reach, or a list?
3. If a connection is refused, is that `EACCES`, `ECONNREFUSED`, or a refusal by number that stops the
   run and says which call it was?

The third one matters more than it looks: the first two are policy, and the third decides whether a
refused program fails in a way a person can read or in a way that looks like its own bug.

Until this is answered, `socket`, `bind`, `listen`, `accept`, `connect`, `sendto` and `recvfrom` are
refused by name, and nothing in the tree is written to make the answer easier to implement later.

## 2. The engine pin

`main` names one engine commit and the branch names another. Moving the pin is a change that makes
every number in this repository belong to a different engine, so it is not a decision to take in a
commit message. It is asked here rather than assumed.
