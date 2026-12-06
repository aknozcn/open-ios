@_exported import FoundationCompat
import Foundation
import OpenIOSScenario

// StoreKit 2 surface. There is no App Store in the simulator. By default no
// product can be loaded, no purchase made and no entitlement exists: loading
// products fails with `OpenIOSStubError` and the transaction streams end at
// once. A scenario file with a `store` section supplies products, the outcome
// of a purchase and the entitlements; nothing is ever charged or verified.

/// Purchases made in this run, newest last. Lives only as long as the process.
private enum SimulatedStore {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var purchased: [Transaction] = []
    nonisolated(unsafe) private static var nextID: UInt64 = 1000

    static func note() {
        guard let store = OpenIOSScenario.scenario.store else { return }
        let items = store.products.count
        let entitled = Set(store.entitled).union(purchasedIDs())
        OpenIOSScenario.markActive("store", "Store: \(items) scripted product\(items == 1 ? "" : "s"), purchase \(store.purchase.rawValue), \(entitled.count) entitled")
    }

    static func purchasedIDs() -> [String] {
        lock.lock()
        defer { lock.unlock() }
        return purchased.map(\.productID)
    }

    static func record(_ productID: String) -> Transaction {
        lock.lock()
        defer { lock.unlock() }
        nextID += 1
        let transaction = Transaction(id: nextID, productID: productID, purchaseDate: OpenIOSScenario.now,
                                      revocationDate: nil, expirationDate: nil)
        purchased.append(transaction)
        return transaction
    }

    static func entitlements() -> [Transaction] {
        let store = OpenIOSScenario.scenario.store
        lock.lock()
        defer { lock.unlock() }
        var seen = Set<String>()
        var out: [Transaction] = []
        for id in (store?.entitled ?? []) where seen.insert(id).inserted {
            out.append(Transaction(id: UInt64(out.count + 1), productID: id, purchaseDate: OpenIOSScenario.now,
                                   revocationDate: nil, expirationDate: nil))
        }
        for t in purchased where seen.insert(t.productID).inserted { out.append(t) }
        return out
    }
}

/// "$4.99" style text for the symbols the scenario is likely to use; any other
/// currency shows its code, so a price is never made up.
private func formatScenarioPrice(_ price: String, currency: String) -> String {
    let symbols = ["USD": "$", "EUR": "\u{20AC}", "GBP": "\u{00A3}", "TRY": "\u{20BA}", "JPY": "\u{00A5}"]
    let digits = Decimal(string: price).map { value -> String in
        let places = price.split(separator: ".").dropFirst().first?.count ?? 0
        return String(format: "%.\(max(places, currency == "JPY" ? 0 : 2))f", NSDecimalNumber(decimal: value).doubleValue)
    } ?? price
    if let symbol = symbols[currency] { return symbol + digits }
    return currency + " " + digits
}

private func storeError(_ operation: String) -> OpenIOSStubError {
    OpenIOSStub.note("StoreKit", "there is no App Store; products cannot be loaded and nothing can be bought.")
    return OpenIOSStubError(framework: "StoreKit", operation: operation)
}

public enum VerificationResult<SignedType> {
    case unverified(SignedType, VerificationError)
    case verified(SignedType)

    public struct VerificationError: Error, Sendable {
        public init() {}
    }

    public var unsafePayloadValue: SignedType {
        switch self {
        case .unverified(let value, _): value
        case .verified(let value): value
        }
    }
}

extension VerificationResult: Sendable where SignedType: Sendable {}

public struct Transaction: Sendable, Identifiable {
    public let id: UInt64
    public let productID: String
    public let purchaseDate: Date
    public let revocationDate: Date?
    public let expirationDate: Date?

    init(id: UInt64, productID: String, purchaseDate: Date, revocationDate: Date?, expirationDate: Date?) {
        self.id = id
        self.productID = productID
        self.purchaseDate = purchaseDate
        self.revocationDate = revocationDate
        self.expirationDate = expirationDate
    }

    /// Never yields: no transaction arrives from outside the app.
    public static var updates: AsyncStream<VerificationResult<Transaction>> {
        AsyncStream { $0.finish() }
    }

    /// Without a scenario nothing is entitled. With one: the scenario's
    /// `entitled` products and the ones bought in this run.
    public static var currentEntitlements: AsyncStream<VerificationResult<Transaction>> {
        SimulatedStore.note()
        let items = SimulatedStore.entitlements()
        return AsyncStream { continuation in
            for item in items { continuation.yield(.verified(item)) }
            continuation.finish()
        }
    }

    public func finish() async {}
}

public enum AppStore {
    public static func sync() async throws {
        throw storeError("AppStore.sync")
    }
}

public struct Product: Identifiable, Hashable, Sendable {
    public static let isOpenIOSSimulatorStub = true

    public let id: String
    public let displayName: String
    public let description: String
    public let price: Decimal
    public let displayPrice: String
    public let subscription: SubscriptionInfo?
    let currencyCode: String

    public var priceFormatStyle: Decimal.FormatStyle.Currency { .currency(code: currencyCode) }
    public var subscriptionPeriodUnitFormatStyle: SubscriptionPeriodUnitFormatStyle { .init() }
    public var subscriptionPeriodFormatStyle: SubscriptionPeriodFormatStyle { .init() }

    /// Fails without a scenario: the App Store is not reachable from the
    /// simulator. With one, returns the scripted products among `identifiers`.
    public static func products(for identifiers: some Collection<String>) async throws -> [Product] {
        guard let store = OpenIOSScenario.scenario.store else { throw storeError("Product.products(for:)") }
        SimulatedStore.note()
        let wanted = Set(identifiers)
        return store.products.filter { wanted.contains($0.id) }.map { Product($0, currency: store.currency) }
    }

    /// Answers with the scenario's purchase outcome. Without a scenario it fails.
    public func purchase() async throws -> PurchaseResult {
        guard let store = OpenIOSScenario.scenario.store else { throw storeError("Product.purchase") }
        defer { SimulatedStore.note() }
        switch store.purchase {
        case .success: return .success(.verified(SimulatedStore.record(id)))
        case .cancelled: return .userCancelled
        case .pending: return .pending
        case .failed:
            throw OpenIOSStubError(framework: "StoreKit", operation: "Product.purchase (the scenario's purchase outcome is failed)")
        }
    }

    init(_ item: StoreProductScenario, currency: String) {
        func map(_ p: StorePeriod) -> SubscriptionPeriod {
            let unit: SubscriptionPeriod.Unit
            switch p.unit {
            case .day: unit = .day
            case .week: unit = .week
            case .month: unit = .month
            case .year: unit = .year
            }
            return SubscriptionPeriod(unit: unit, value: p.value)
        }
        id = item.id
        displayName = item.name
        description = item.description
        price = Decimal(string: item.price) ?? 0
        displayPrice = item.displayPrice ?? formatScenarioPrice(item.price, currency: currency)
        currencyCode = currency
        subscription = item.period.map { period in
            SubscriptionInfo(subscriptionPeriod: map(period),
                             introductoryOffer: item.freeTrial.map { SubscriptionOffer(paymentMode: .freeTrial, period: map($0)) })
        }
    }

    public enum PurchaseResult: Sendable {
        case success(VerificationResult<Transaction>)
        case userCancelled
        case pending
    }

    public struct SubscriptionInfo: Hashable, Sendable {
        public let subscriptionPeriod: SubscriptionPeriod
        public let introductoryOffer: SubscriptionOffer?
    }

    public struct SubscriptionPeriod: Hashable, Sendable {
        public enum Unit: Int, Hashable, Sendable { case day, week, month, year }
        public let unit: Unit
        public let value: Int
    }

    public struct SubscriptionOffer: Hashable, Sendable {
        public enum PaymentMode: Int, Hashable, Sendable { case freeTrial, payAsYouGo, payUpFront }
        public let paymentMode: PaymentMode
        public let period: SubscriptionPeriod
    }

    /// "month", "year", ... (English only).
    public struct SubscriptionPeriodUnitFormatStyle: Hashable, Sendable {
        public func format(_ unit: SubscriptionPeriod.Unit) -> String {
            switch unit {
            case .day: "day"
            case .week: "week"
            case .month: "month"
            case .year: "year"
            }
        }
    }

    /// "1 month", "3 days", ... (English only).
    public struct SubscriptionPeriodFormatStyle: Hashable, Sendable {
        public func format(_ period: SubscriptionPeriod) -> String {
            let unit = SubscriptionPeriodUnitFormatStyle().format(period.unit)
            return "\(period.value) \(unit)\(period.value == 1 ? "" : "s")"
        }
    }
}

extension Product.SubscriptionPeriod.Unit {
    public func formatted(_ style: Product.SubscriptionPeriodUnitFormatStyle) -> String { style.format(self) }
}

extension Product.SubscriptionPeriod {
    public func formatted(_ style: Product.SubscriptionPeriodFormatStyle) -> String { style.format(self) }
}
