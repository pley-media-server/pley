import Foundation
import os
import PleyAuth
import PleyCommon
@testable import PleyData
import PleyModel
import PleyNetwork
import PleyTesting
import Testing

/// The server's other addresses (docs/API.md, "The server's other
/// addresses"): kept with the saved server, and tried when its address
/// stops answering, each only once the server there proves itself.
@Suite struct OtherAddressesTests {
    private func session(_ store: any TokenStore, servers: ServerRepository) -> SessionManager {
        SessionManager(transport: HTTPTransport(userAgent: "pleyApple/9.9.9 (iOS 18.1; iPhone)"), tokenStore: store,
                       servers: servers, client: .ios, sleep: { _ in })
    }

    private func started() async throws -> FixtureServer {
        let server = FixtureServer()
        try await server.start()
        return server
    }

    /// An address where nothing answers: a fixture's, stopped.
    private func nothingAnswers() async throws -> String {
        let gone = FixtureServer()
        let origin = try await gone.start()
        gone.stop()
        return origin
    }

    /// A sign-in `server` gave, with its grant's key, kept for `issuer`:
    /// the address the app saved the server at.
    private func signIn(from server: FixtureServer, keptFor issuer: String,
                        in store: MemoryTokenStore) async throws -> (FixtureServer.Tokens, ServerProof) {
        let given = server.issueTokens()
        let key = FixtureServer.proofKey(grant: given.grant)
        let proof = try #require(ServerProof(serverId: FixtureServer.serverId, proofId: key.id, proofKey: key.key))
        try await store.save(StoredTokens(
            issuer: issuer, clientID: AppClient.ios.clientID, tokenEndpoint: issuer + "/api/oauth/token",
            revocationEndpoint: issuer + "/api/oauth/revoke", accessToken: given.accessToken,
            accessExpiresAt: Date().addingTimeInterval(3600), refreshToken: given.refreshToken,
            scope: FixtureServer.allScopes, proof: proof))
        return (given, proof)
    }

    /// A sign-in to another server, kept for `issuer`.
    private func anotherServersSignIn(at issuer: String) -> StoredTokens {
        StoredTokens(issuer: issuer, clientID: AppClient.ios.clientID, tokenEndpoint: issuer + "/api/oauth/token",
                     revocationEndpoint: issuer + "/api/oauth/revoke", accessToken: "theirs",
                     accessExpiresAt: Date().addingTimeInterval(3600), refreshToken: nil,
                     scope: FixtureServer.allScopes)
    }

    @Test func aServerThatDoesntAnswerOpensAtTheFirstOtherAddressThatProvesIt() async throws {
        let impostor = try await started()
        defer { impostor.stop() }
        impostor.answerProofs(.wrongProof)
        let server = try await started()
        defer { server.stop() }
        let saved = try await nothingAnswers()
        server.answer(path: "/api/server/addresses", status: 200, json: """
            {"server_id":"\(FixtureServer.serverId)","addresses":[{"url":"\(saved)","network":"local"},
            {"url":"\(server.origin)","network":"tailscale"}]}
            """)
        let store = MemoryTokenStore()
        let (given, proof) = try await signIn(from: server, keptFor: saved, in: store)
        let servers = ServerRepository(store: MemoryServerListStore([
            SavedServer(origin: saved, name: "Living Room", lastUsed: Date(), others: [impostor.origin, server.origin]),
        ]))
        let session = session(store, servers: servers)
        let moves = OSAllocatedUnfairLock<[String]>(initialState: [])
        await session.whenMoved { old, new in moves.withLock { $0.append("\(old) → \(new)") } }

        guard case .signedIn(let user) = try await session.open(origin: saved) else {
            Issue.record("the server wasn't opened at its other address")
            return
        }
        #expect(user.name == "Alex")
        #expect(await session.origin == server.origin)
        #expect(moves.withLock { $0 } == ["\(saved) → \(server.origin)"])
        // The same sign-in, with the new address's issuer and endpoints.
        let moved = try #require(try await store.load(issuer: server.origin))
        #expect(moved.accessToken == given.accessToken && moved.refreshToken == given.refreshToken)
        #expect(moved.proof == proof)
        #expect(moved.tokenEndpoint.hasPrefix(server.origin + "/"))
        #expect(moved.revocationEndpoint.hasPrefix(server.origin + "/"))
        #expect(try await store.load(issuer: saved) == nil)
        // The server is saved at its new address, and its others are what it tells now.
        let entry = try #require(await servers.saved().first)
        #expect(await servers.saved().count == 1)
        #expect(entry.origin == server.origin && entry.others == [saved])
        // What couldn't prove itself was sent a challenge and nothing else.
        #expect(impostor.proofRequests.count == 1)
        #expect(impostor.journal.allSatisfy { $0.path == "/api/server" && $0.headers["authorization"] == nil })
    }

    @Test func noOtherAddressThatProvesItMeansNoMove() async throws {
        let impostor = try await started()
        defer { impostor.stop() }
        impostor.answerProofs(.wrongId)
        let server = try await started()
        defer { server.stop() }
        let saved = try await nothingAnswers()
        let store = MemoryTokenStore()
        _ = try await signIn(from: server, keptFor: saved, in: store)
        let servers = ServerRepository(store: MemoryServerListStore([
            SavedServer(origin: saved, name: "Living Room", lastUsed: Date(), others: [impostor.origin]),
        ]))
        do {
            _ = try await session(store, servers: servers).open(origin: saved)
            Issue.record("opened where nothing proved itself")
        } catch let error as PleyError {
            #expect(error.noAnswer)
        }
        #expect(try await store.load(issuer: saved) != nil)
        #expect(await servers.saved().first?.origin == saved)
        #expect(impostor.journal.allSatisfy { $0.headers["authorization"] == nil })
    }

    @Test func aServerNeverMovesOntoAnotherSavedServersHost() async throws {
        let server = try await started()
        defer { server.stop() }
        let saved = try await nothingAnswers()
        let store = MemoryTokenStore()
        _ = try await signIn(from: server, keptFor: saved, in: store)
        // Another saved server answers at the address the first would move
        // to, and its sign-in is kept there.
        let theirs = anotherServersSignIn(at: server.origin)
        try await store.save(theirs)
        let servers = ServerRepository(store: MemoryServerListStore([
            SavedServer(origin: saved, name: "Living Room", lastUsed: Date(), others: [server.origin]),
            SavedServer(origin: server.origin, name: "Den", lastUsed: Date()),
        ]))
        do {
            _ = try await session(store, servers: servers).open(origin: saved)
            Issue.record("moved onto another saved server's address")
        } catch let error as PleyError {
            #expect(error.noAnswer)
        }
        #expect(try await store.load(issuer: server.origin) == theirs)
        #expect(try await store.load(issuer: saved) != nil)
        #expect(await servers.saved().map(\.origin) == [saved, server.origin])
        // Not even a challenge went there.
        #expect(server.proofRequests.isEmpty)
    }

    @Test func aSignInMovesOverNoOtherServersSignIn() async throws {
        let server = try await started()
        defer { server.stop() }
        let saved = try await nothingAnswers()
        let store = MemoryTokenStore()
        _ = try await signIn(from: server, keptFor: saved, in: store)
        let theirs = anotherServersSignIn(at: server.origin)
        try await store.save(theirs)
        let endpoints = EndpointClient(transport: HTTPTransport(userAgent: "pleyApple/9.9.9 (iOS 18.1; iPhone)"))
        await #expect(throws: AuthError.otherServer) {
            _ = try await AddressMove.moveSignIn(from: saved, to: server.origin, store: store, endpoints: endpoints)
        }
        #expect(try await store.load(issuer: server.origin) == theirs)
        #expect(try await store.load(issuer: saved) != nil)
    }

    @Test func aServerOpenedWithoutTheNetworkMovesWhenItsAddressDoesntAnswer() async throws {
        let server = try await started()
        defer { server.stop() }
        let saved = try await nothingAnswers()
        let store = MemoryTokenStore()
        _ = try await signIn(from: server, keptFor: saved, in: store)
        let servers = ServerRepository(store: MemoryServerListStore([
            SavedServer(origin: saved, name: "Living Room", lastUsed: Date(), others: [server.origin]),
        ]))
        let session = session(store, servers: servers)
        #expect(await session.openSaved(origin: saved))
        await #expect(throws: PleyError.self) { try await session.reconnected() }
        #expect(await session.moveToAnotherAddress())
        try await session.reconnected()
        #expect(await session.origin == server.origin)
        #expect(await session.serverInfo?.name == "Living Room")
        #expect(await session.metadata?.issuer == server.origin)
        let api = try #require(await session.api)
        #expect(try await api.me().name == "Alex")
        // An older server has no other addresses to tell: none are kept.
        #expect(await servers.saved().first?.others == [])
    }

    @Test func theListKeepsAServersOtherAddressesAndMovesIt() async throws {
        let repository = ServerRepository(store: MemoryServerListStore())
        let home = "http://192.168.1.20:7539"
        let tailnet = "https://nas.tail1234.ts.net"
        let ip = "http://100.101.102.103:7539"
        try await repository.remember(SavedServer(origin: home, name: "NAS", lastUsed: Date(timeIntervalSince1970: 10)))
        try await repository.keepOthers([tailnet, ip], origin: home)
        // Opened again: the others stay with it.
        try await repository.remember(SavedServer(origin: home, name: "NAS", lastUsed: Date(timeIntervalSince1970: 20)))
        #expect(await repository.saved().first?.others == [tailnet, ip])
        try await repository.move(from: home, to: tailnet)
        let moved = try #require(await repository.saved().first)
        #expect(await repository.saved().count == 1)
        #expect(moved.origin == tailnet && moved.others == [home, ip])
    }

    @Test func aServersSettingsFollowItToItsNewAddress() throws {
        let name = "pley-test-\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        let settings = AppSettings(defaults: defaults)
        let old = "https://pley.example.com"
        let new = "http://100.101.102.103:7539"
        // Another server whose address begins as this one's does.
        let other = "https://pley.example.com.au"
        for origin in [old, other] {
            settings.setLastProfile(2, origin: origin)
            settings.setHousehold([(id: 2, name: "Alex"), (id: 3, name: "Sam")], origin: origin)
            settings.rememberSearch("arrival", origin: origin, profileId: 2)
            settings.setLibraryView("tab=all", origin: origin, profileId: 2, libraryId: 1)
            settings.setListening(ListeningLog(seconds: ["2026-12-06": 60]), origin: origin, profileId: 2)
            settings.keepLiveView(origin: origin, profileId: 2, category: "favorites", view: "guide", channel: 7)
        }
        settings.moveServer(from: old, to: new)
        #expect(settings.lastProfile(origin: new) == 2 && settings.lastProfile(origin: old) == nil)
        #expect(settings.household(origin: new).map(\.id) == [2, 3] && settings.household(origin: old).isEmpty)
        #expect(settings.recentSearches(origin: new, profileId: 2) == ["arrival"])
        #expect(settings.recentSearches(origin: old, profileId: 2).isEmpty)
        #expect(settings.libraryView(origin: new, profileId: 2, libraryId: 1) == "tab=all")
        #expect(settings.listening(origin: new, profileId: 2).seconds == ["2026-12-06": 60])
        #expect(settings.listening(origin: old, profileId: 2).seconds.isEmpty)
        #expect(settings.liveView(origin: new, profileId: 2)
            == AppSettings.LiveView(category: "favorites", view: "guide", channel: 7))
        #expect(settings.liveView(origin: old, profileId: 2) == AppSettings.LiveView())
        // The other server keeps its own.
        #expect(settings.lastProfile(origin: other) == 2)
        #expect(settings.recentSearches(origin: other, profileId: 2) == ["arrival"])
        #expect(settings.listening(origin: other, profileId: 2).seconds == ["2026-12-06": 60])
        #expect(settings.liveView(origin: other, profileId: 2).channel == 7)
    }
}
