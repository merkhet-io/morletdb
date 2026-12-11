// Finite append protocol: one recording, two writers, two chunk positions,
// two bit-distinct payloads. An offset is a chunk index; the SQL adapter scales
// it by two samples. Transactions and acknowledgements are separate actions.
module append {
  type Client = { phase: str, offset: int, payload: int, result: str }
  type State = {
    chunks: List[int], checkpoint: int, owner: int,
    clients: int -> Client, staged: List[int], acked: Set[(int, int)],
    previous: List[int], previousEnd: int, event: str, actor: int
  }
  val writers = Set(0, 1)
  pure val idle = { phase: "idle", offset: 0, payload: 0, result: "none" }
  var s: State

  action init = s' = {
    chunks: [], checkpoint: 0, owner: -1,
    clients: Map(0 -> idle, 1 -> idle), staged: [], acked: Set(),
    previous: [], previousEnd: 0, event: "init", actor: -1
  }

  action request(w: int, offset: int, payload: int): bool = all {
    s.clients.get(w).phase == "idle",
    s' = { ...s, clients: s.clients.set(w,
      { phase: "waiting", offset: offset, payload: payload, result: "none" }),
      previous: s.chunks, previousEnd: s.checkpoint, event: "request", actor: w }
  }

  // SQL SELECT ... FOR UPDATE precedes replay and checkpoint checks.
  action execute(w: int): bool = {
    val c = s.clients.get(w)
    val result = if (c.offset < s.chunks.length()) {
      if (s.chunks.nth(c.offset) == c.payload) "replay" else "conflict"
    } else if (c.offset == s.checkpoint) "new" else "gap"
    val staged = if (result == "new") s.chunks.append(c.payload) else s.chunks
    all {
      s.owner == -1,
      c.phase == "waiting",
      s' = { ...s, owner: if (Set("new", "replay").contains(result)) w else -1, staged: staged,
        clients: s.clients.set(w, { ...c, phase: if (Set("new", "replay").contains(result)) "tx" else "failed", result: result }),
        previous: s.chunks, previousEnd: s.checkpoint, event: "execute", actor: w }
    }
  }

  action commit(w: int): bool = {
    val c = s.clients.get(w)
    all {
      s.owner == w, c.phase == "tx", Set("new", "replay").contains(c.result),
      s' = { ...s, chunks: s.staged, checkpoint: s.staged.length(), owner: -1,
        staged: [], clients: s.clients.set(w, { ...c, phase: "reply" }),
        previous: s.chunks, previousEnd: s.checkpoint, event: "commit", actor: w }
    }
  }

  action rollback(w: int): bool = all {
    Set("tx", "failed").contains(s.clients.get(w).phase),
    s' = { ...s, owner: if (s.owner == w) -1 else s.owner,
      staged: if (s.owner == w) [] else s.staged, clients: s.clients.set(w, idle),
      previous: s.chunks, previousEnd: s.checkpoint, event: "rollback", actor: w }
  }

  // Closing an uncommitted session rolls back; its request can be retried.
  action crash(w: int): bool = {
    val c = s.clients.get(w)
    all {
      Set("tx", "failed").contains(c.phase),
      s' = { ...s, owner: if (s.owner == w) -1 else s.owner,
        staged: if (s.owner == w) [] else s.staged,
        clients: s.clients.set(w, { ...c, phase: "waiting", result: "none" }),
        previous: s.chunks, previousEnd: s.checkpoint, event: "crash", actor: w }
    }
  }

  // Commit succeeded, but the client cannot distinguish it from a failed call.
  action loseReply(w: int): bool = {
    val c = s.clients.get(w)
    all {
      c.phase == "reply",
      s' = { ...s, clients: s.clients.set(w, { ...c, phase: "waiting", result: "none" }),
        previous: s.chunks, previousEnd: s.checkpoint, event: "loseReply", actor: w }
    }
  }

  action acknowledge(w: int): bool = {
    val c = s.clients.get(w)
    all {
      c.phase == "reply",
      s' = { ...s, clients: s.clients.set(w, idle), acked: s.acked.union(Set((c.offset, c.payload))),
        previous: s.chunks, previousEnd: s.checkpoint, event: "acknowledge", actor: w }
    }
  }

  action step = {
    nondet w = writers.oneOf()
    nondet offset = Set(0, 1).oneOf()
    nondet payload = Set(0, 1).oneOf()
    any { request(w, offset, payload), execute(w), commit(w), rollback(w),
          crash(w), loseReply(w), acknowledge(w) }
  }

  val checkpointExact = s.checkpoint == s.chunks.length()
  val prefixPreserved = all {
    s.previous.length() <= s.chunks.length(),
    s.previous.indices().forall(i => s.previous.nth(i) == s.chunks.nth(i))
  }
  val onlyCommitWrites = s.event == "commit" or
    (s.chunks == s.previous and s.checkpoint == s.previousEnd)
  val acknowledgedDurable = s.acked.forall(pair =>
    pair._1 < s.chunks.length() and s.chunks.nth(pair._1) == pair._2)
  val oneTransaction = writers.forall(w =>
    (s.clients.get(w).phase == "tx") == (s.owner == w))
  val replayNoop = if (s.event == "commit") {
    if (s.clients.get(s.actor).result == "replay")
      s.chunks == s.previous and s.checkpoint == s.previousEnd
    else s.chunks.length() == s.previous.length() + 1
  } else true
  // Check classification independently of the transition's result label.
  val outcomeCorrect = if (s.event == "execute") {
    val c = s.clients.get(s.actor)
    if (c.offset < s.previous.length()) {
      if (s.previous.nth(c.offset) == c.payload) c.result == "replay"
      else c.result == "conflict"
    } else if (c.offset == s.previousEnd) c.result == "new"
    else c.result == "gap"
  } else true
  val safety = outcomeCorrect and checkpointExact and prefixPreserved and onlyCommitWrites and
    acknowledgedDurable and oneTransaction and replayNoop
}
