import Foundation
import PleyAuth
import PleyCommon
import PleyModel
import PleyNetwork

/// Where the app stands with the server it opened.
public enum SessionState: Sendable, Equatable {
    /// The server is Pley and can sign the app in; no sign-in is kept.
    case signedOut(ServerMetadata)
    /// Signed in, acting as `User`.
    case signedIn(User)
}

/// Something the screens hear about, wherever it happens.
public enum SessionEvent: Sendable, Equatable {
    /// The app was signed out of `origin` without being asked to; `message` says why.
    case signedOut(origin: String, message: String)
}

/// The server the app has open, and its sign-in: its `Tokens`, an
/// `APIClient` with them, the typed calls and the profile switcher. One
/// server at a time.
public actor SessionManager {
    /// Sign-ins that ended without the person asking, for the screens.
    public nonisolated let events: AsyncStream<SessionEvent>
    public nonisolated let client: AppClient

    private let continuation: AsyncStream<SessionEvent>.Continuation
    private let transport: HTTPTransport
    private let endpoints: EndpointClient
    private let tokenStore: any TokenStore
    private let servers: ServerRepository
    private let clock: @Sendable () -> Date
    private let sleep: @Sendable (Duration) async throws -> Void

    public private(set) var origin: String?
    public private(set) var serverID: String?
    public private(set) var serverInfo: ServerInfo?
    public private(set) var metadata: ServerMetadata?
    public private(set) var tokens: Tokens?
    /// The server's API: with the tokens when signed in, without before.
    public private(set) var api: PleyAPI?
    public private(set) var profiles: ProfileSwitcher?
    private var listener: Task<Void, Never>?
    /// Told when a server moved to another of its addresses (`whenMoved`).
    private var moved: (@Sendable (_ from: String, _ to: String) async -> Void)?

    public init(transport: HTTPTransport, tokenStore: any TokenStore = KeychainTokenStore(),
                servers: ServerRepository, client: AppClient = .current,
                clock: @escaping @Sendable () -> Date = { Date() },
                sleep: @escaping @Sendable (Duration) async throws -> Void = { try await Task.sleep(for: $0) }) {
        self.transport = transport
        endpoints = EndpointClient(transport: transport)
        self.tokenStore = tokenStore
        self.servers = servers
        self.client = client
        self.clock = clock
        self.sleep = sleep
        (events, continuation) = AsyncStream.makeStream(of: SessionEvent.self, bufferingPolicy: .bufferingNewest(16))
    }

    deinit {
        listener?.cancel()
        continuation.finish()
    }

    /// Opens the server at `origin` (found on the network with `id`, or
    /// typed): checks it is Pley, reads where it signs apps in, and uses
    /// the sign-in kept for it, if any and the server still accepts it.
    /// A saved server that doesn't answer there is opened at the first of
    /// its other addresses where it proves itself (`moveToOther`).
    public func open(origin: String, id: String? = nil) async throws -> SessionState {
        try await open(origin: origin, id: id, fallBack: true)
    }

    /// `handler` is told, before anything uses the new address, when a
    /// server moved to another of its addresses: what the app keeps by the
    /// server's address follows it.
    public func whenMoved(_ handler: @escaping @Sendable (_ from: String, _ to: String) async -> Void) {
        moved = handler
    }

    private func open(origin: String, id: String?, fallBack: Bool) async throws -> SessionState {
        guard let home = Addresses.origin(origin) else { throw AuthError.notAnAddress }
        close()
        let plainAPI = PleyAPI(client: APIClient(origin: home, tokens: nil, transport: transport))
        let info: ServerInfo
        do {
            info = try await Self.check(plainAPI, origin: home)
        } catch let error as PleyError where error.noAnswer && fallBack {
            guard let other = await moveToOther(from: home) else { throw error }
            return try await open(origin: other.address, id: id, fallBack: false)
        }
        let metadata = try await ServerMetadata.fetch(home, endpoints: endpoints)
        self.origin = home
        serverID = id
        serverInfo = info
        self.metadata = metadata
        api = plainAPI
        guard try await tokenStore.load(issuer: metadata.issuer) != nil else { return .signedOut(metadata) }
        do {
            return .signedIn(try await adopt())
        } catch PleyError.signedOut {
            detach()
            return .signedOut(metadata)
        }
    }

    /// How long a home address's server gets to answer the first check:
    /// away from home it never does, and starting offline shouldn't wait.
    public static let homeCheck: Duration = .seconds(3)

    /// Opens the server at `origin` without the network, with the sign-in
    /// kept for it (a server's issuer is its origin): the server didn't
    /// answer, and the app starts from what it saved. `false` when no
    /// sign-in is kept. `reconnected()` reads the rest once it answers.
    public func openSaved(origin: String, id: String? = nil) async -> Bool {
        guard let home = Addresses.origin(origin) else { return false }
        let kept = (try? await tokenStore.load(issuer: home)) ?? nil
        guard kept != nil else { return false }
        close()
        self.origin = home
        serverID = id
        attach(issuer: home, origin: home)
        return true
    }

    /// The server answered again after `openSaved`: what it is and where it
    /// signs in are read now. Throws when it still can't be reached, or
    /// when what answers can't prove it is the server signed in to.
    public func reconnected() async throws {
        guard let origin, let api else { throw PleyError.signedOut }
        let info = try await api.server()
        try await tokens?.proveServer()
        serverInfo = info
        if metadata == nil { metadata = try? await ServerMetadata.fetch(origin, endpoints: endpoints) }
        await learnAddresses()
    }

    /// The open server doesn't answer at its address: moves it, and its
    /// sign-in, to the first of its other addresses where it proves itself.
    /// `true` when it moved; `reconnected()` then reads the rest there.
    public func moveToAnotherAddress() async -> Bool {
        guard let origin, tokens != nil, let other = await moveToOther(from: origin) else { return false }
        // Another server opened meanwhile stays open; this one is kept at its new address all the same.
        guard self.origin == origin else { return false }
        self.origin = other.address
        metadata = other.metadata
        attach(issuer: other.metadata.issuer, origin: other.address)
        return true
    }

    /// Reads the open server's other addresses and keeps them with it
    /// (`Servers.keep`): after signing in, and each time the app reaches
    /// the server at start. A server from before them answers `404`, and
    /// so has none; one that doesn't answer keeps those it had.
    public func learnAddresses() async {
        guard let origin, let api, tokens != nil else { return }
        let answer: Data
        do {
            answer = try await api.serverAddresses()
        } catch PleyError.unreadable, PleyError.api, PleyError.redirected, PleyError.tooLarge {
            answer = Data()
        } catch {
            return
        }
        try? await servers.keepOthers(Servers.keep(saved: origin, answer: answer), origin: origin)
    }

    /// `GET /api/server`, 3 s at most for a home address.
    private static func check(_ api: PleyAPI, origin: String) async throws -> ServerInfo {
        let host = URL(string: origin)?.host(percentEncoded: false) ?? ""
        guard Servers.isLocalHost(host) else { return try await api.server() }
        return try await withThrowingTaskGroup(of: ServerInfo?.self) { group in
            group.addTask { try await api.server() }
            group.addTask {
                try await Task.sleep(for: homeCheck)
                return nil
            }
            defer { group.cancelAll() }
            guard let first = try await group.next(), let info = first else { throw PleyError.timedOut }
            return info
        }
    }

    /// Signs in through the server's page (iPhone, iPad and Mac).
    public func signInWithBrowser(authenticator: any WebAuthenticator) async throws -> User {
        guard client.signsInWithBrowser else { throw AuthError.noBrowser }
        let (home, metadata) = try opened()
        _ = try await WebSignIn(client: client, clock: clock)
            .run(origin: home, metadata: metadata, authenticator: authenticator, store: tokenStore,
                 endpoints: endpoints)
        return try await adopt()
    }

    /// Signing in with a code for the open server. When
    /// `waitForApproval` returns, call `completeSignIn()`.
    public func deviceSignIn() throws -> DeviceSignIn {
        guard client.signsInWithCode else { throw AuthError.noCodes }
        let (_, metadata) = try opened()
        return DeviceSignIn(metadata: metadata, client: client, store: tokenStore, endpoints: endpoints, clock: clock,
                            sleep: sleep)
    }

    /// Uses the sign-in just kept for the open server (after a code was allowed).
    public func completeSignIn() async throws -> User {
        _ = try opened()
        return try await adopt()
    }

    /// Ends this app's sign-in on the server and forgets its tokens.
    public func signOut() async {
        await tokens?.signOut()
        detach()
    }

    /// Signs out, then removes the server from the list.
    public func forget() async throws {
        let origin = self.origin
        await signOut()
        if let origin { try await servers.forget(origin: origin) }
        close()
    }

    /// Signs out of the saved server at `origin`, open or not, then removes
    /// it from the list. A server that isn't open is signed out with the
    /// endpoints its sign-in was kept with, so nothing is fetched first.
    public func forget(origin: String) async throws {
        if origin == self.origin {
            try await forget()
            return
        }
        // A server's issuer is its origin (ServerMetadata checks it).
        await Tokens(issuer: origin, store: tokenStore, endpoints: endpoints, clock: clock).signOut()
        try await servers.forget(origin: origin)
    }

    // MARK: Inside

    private func opened() throws -> (String, ServerMetadata) {
        guard let origin, let metadata else { throw AuthError.notAnAddress }
        return (origin, metadata)
    }

    /// Uses the tokens kept for the open server: who they act as, and the
    /// server goes to the top of the list.
    private func adopt() async throws -> User {
        let (home, metadata) = try opened()
        if tokens == nil { attach(issuer: metadata.issuer, origin: home) }
        guard let api else { throw PleyError.signedOut }
        let user = try await api.me()
        try? await servers.remember(SavedServer(origin: home, name: serverInfo?.name ?? home, id: serverID,
                                                lastUsed: clock()))
        await learnAddresses()
        return user
    }

    /// The saved server at `failed` doesn't answer: tries its other
    /// addresses, 3 s each, those on the same network as `failed` last
    /// (`Servers.tryOrder`), sending each nothing but a proof's challenge.
    /// Never one with plain http beyond the home network and the tailnet,
    /// nor one on the host of another saved server (`Servers.moveOrder`).
    /// The first where the server proves it holds the sign-in's key becomes
    /// its address: the sign-in moves there with its issuer and endpoints
    /// read again, the list keeps the server there with `failed` first among
    /// its others, and `moved` is told. `nil` when none proves it, or when
    /// the sign-in has no key to check it with.
    private func moveToOther(from failed: String) async -> (address: String, metadata: ServerMetadata)? {
        let all = await servers.saved()
        guard let saved = all.first(where: { $0.origin == failed }), !saved.others.isEmpty,
              let kept = (try? await tokenStore.load(issuer: failed)) ?? nil, let proof = kept.proof
        else { return nil }
        let elsewhere = all.filter { $0.origin != failed }.map(\.origin)
        let order = Servers.moveOrder(failed: failed, kept: saved.others, elsewhere: elsewhere)
        guard let address = await AddressMove.firstProving(order, proof: proof, endpoints: endpoints) else {
            return nil
        }
        let metadata: ServerMetadata
        do {
            metadata = try await AddressMove.moveSignIn(from: failed, to: address, store: tokenStore,
                                                        endpoints: endpoints)
        } catch {
            Log.auth.error("the sign-in couldn't move to the server's other address")
            return nil
        }
        try? await servers.move(from: failed, to: address)
        Log.auth.info("the server answers at another of its addresses: moved there")
        await moved?(failed, address)
        return (address, metadata)
    }

    private func attach(issuer: String, origin: String) {
        let tokens = Tokens(issuer: issuer, store: tokenStore, endpoints: endpoints, clock: clock)
        let api = PleyAPI(client: APIClient(origin: origin, tokens: tokens, transport: transport))
        self.tokens = tokens
        self.api = api
        profiles = ProfileSwitcher(api: api, tokens: tokens)
        listener?.cancel()
        listener = Task { [weak self] in
            for await event in tokens.events {
                await self?.heard(event, from: tokens)
            }
        }
    }

    private func heard(_ event: AuthEvent, from source: Tokens) {
        guard source === tokens, case .signedOut(_, let reason) = event, let origin else { return }
        detach()
        continuation.yield(.signedOut(origin: origin, message: reason.message))
    }

    /// Back to the open server without a sign-in.
    private func detach() {
        listener?.cancel()
        listener = nil
        tokens = nil
        profiles = nil
        api = origin.map { PleyAPI(client: APIClient(origin: $0, tokens: nil, transport: transport)) }
    }

    private func close() {
        detach()
        origin = nil
        serverID = nil
        serverInfo = nil
        metadata = nil
        api = nil
    }
}
