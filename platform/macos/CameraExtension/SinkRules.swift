// SPDX-License-Identifier: GPL-3.0-or-later

/// How long the sink waits before it asks the framework for the next sample
/// buffer. The framework may answer a request straight away with no sample
/// (nothing is queued, or the feeder is gone); if every such answer were
/// followed by a new request, a silent feeder would keep the extension
/// busy for nothing. So an empty answer is followed by a pause that doubles
/// while answers stay empty, up to `cap`. After a delivered sample the next
/// request comes at once when more are waiting, else after `rest`, which is
/// shorter than a frame interval so a 30 Hz feeder's next frame is not held
/// a whole interval. Times in nanoseconds. The values and their precedents
/// are recorded in docs/roadmap.md, section 9, spike S1 part 2.
public struct SinkWait {
    public static let firstEmptyWait: UInt64 = 4_000_000
    public static let cap: UInt64 = 100_000_000
    /// A third of a 30 fps frame interval, the period of OBS's sink polling
    /// timer (obsproject/obs-studio@6b658101, plugins/mac-virtualcam/src/
    /// camera-extension/OBSCameraDeviceSource.swift L278-288).
    public static let rest: UInt64 = 11_111_111

    /// The wait after the last empty request; zero after a delivered sample.
    private var emptyWait: UInt64 = 0

    public init() {}

    /// The wait before the next request, given how the last one completed.
    /// `moreWaiting` counts only with a delivered sample: an empty request
    /// never leads to an immediate one.
    public mutating func next(delivered: Bool, moreWaiting: Bool) -> UInt64 {
        if delivered {
            emptyWait = 0
            return moreWaiting ? 0 : Self.rest
        }
        emptyWait = emptyWait == 0 ? Self.firstEmptyWait : min(emptyWait * 2, Self.cap)
        return emptyWait
    }
}

/// One feeding session: `owner`'s requests for sample buffers. `number`
/// tells sessions of the same owner apart, so a completion handler of an
/// ended session is recognised even after a quick stop and start.
public struct SinkSession<Client: Equatable>: Equatable {
    public let owner: Client
    let number: UInt64
}

/// Who takes frames from the sink: the newest client authorised for it, one
/// session at a time. `authorize` and `start` return a session when one
/// begins; the caller then starts requesting for it, and every completion
/// handler asks `isCurrent` before doing anything.
public struct SinkOwnership<Client: Equatable> {
    public private(set) var authorized: Client?
    public private(set) var session: SinkSession<Client>?
    private var sessions: UInt64 = 0

    public init() {}

    /// Records the newest authorised client. When another session is
    /// feeding, the new client takes it over at once.
    public mutating func authorize(_ client: Client) -> SinkSession<Client>? {
        authorized = client
        return session == nil ? nil : begin(for: client)
    }

    /// The sink stream started: a session for the newest authorised client,
    /// unless that client's session is already running. With no authorised
    /// client, `fallback` (the sink's first streaming client) becomes the
    /// feeder: the header does not promise an authorisation before every
    /// start, and a stop forgets the feeder.
    public mutating func start(fallback: Client? = nil) -> SinkSession<Client>? {
        if authorized == nil { authorized = fallback }
        guard let authorized, session?.owner != authorized else { return nil }
        return begin(for: authorized)
    }

    /// The sink stream stopped: the session ends and the feeder is
    /// forgotten, so a later start never pulls from a client that is gone.
    public mutating func stop() {
        session = nil
        authorized = nil
    }

    /// A client left the provider (a killed feeder sends no stop). Only the
    /// owner's or the authorised client's departure changes anything. When
    /// one of them leaves and another client is still streaming into the
    /// sink (`stillStreaming`, which may still list the one leaving), a
    /// session begins for that client and is returned: it never stopped, so
    /// no start would come for it.
    public mutating func disconnected(_ client: Client, stillStreaming: [Client])
        -> SinkSession<Client>?
    {
        guard session?.owner == client || authorized == client else { return nil }
        if session?.owner == client { session = nil }
        if authorized == client { authorized = nil }
        guard session == nil,
            let next = authorized ?? stillStreaming.first(where: { $0 != client })
        else { return nil }
        return handOver(to: next)
    }

    /// A request of `candidate` completed with no sample. When the owner is
    /// no longer streaming into the sink (it took over and never started,
    /// or stopped its own stream while another client kept the sink
    /// running, so no stop came) and another client is, the session is
    /// handed to that client and returned. An owner still in the list keeps
    /// its session: a feeder that pauses must not lose it.
    public mutating func emptyAnswer(
        for candidate: SinkSession<Client>, stillStreaming: [Client]
    ) -> SinkSession<Client>? {
        guard isCurrent(candidate), !stillStreaming.contains(candidate.owner),
            let next = stillStreaming.first
        else { return nil }
        return handOver(to: next)
    }

    public func isCurrent(_ candidate: SinkSession<Client>) -> Bool {
        session == candidate
    }

    private mutating func handOver(to client: Client) -> SinkSession<Client> {
        authorized = client
        return begin(for: client)
    }

    private mutating func begin(for client: Client) -> SinkSession<Client> {
        sessions &+= 1
        let started = SinkSession(owner: client, number: sessions)
        session = started
        return started
    }
}
