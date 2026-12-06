@_exported import FoundationCompat
import Foundation

// StoreKit 2 surface. There is no App Store in the simulator: no product can be
// loaded, no purchase made and no entitlement exists. Loading products fails
// with `OpenIOSStubError`; the transaction streams end immediately.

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
    public let revocationDate: Date?
    public let expirationDate: Date?

    init(id: UInt64, productID: String, revocationDate: Date?, expirationDate: Date?) {
        self.id = id
        self.productID = productID
        self.revocationDate = revocationDate
        self.expirationDate = expirationDate
    }

    /// Never yields: no transaction can arrive.
    public static var updates: AsyncStream<VerificationResult<Transaction>> {
        AsyncStream { $0.finish() }
    }

    /// Never yields: no purchase is ever entitled.
    public static var currentEntitlements: AsyncStream<VerificationResult<Transaction>> {
        AsyncStream { $0.finish() }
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

    public var priceFormatStyle: Decimal.FormatStyle.Currency { .currency(code: "USD") }
    public var subscriptionPeriodUnitFormatStyle: SubscriptionPeriodUnitFormatStyle { .init() }
    public var subscriptionPeriodFormatStyle: SubscriptionPeriodFormatStyle { .init() }

    /// Always fails: the App Store is not reachable from the simulator.
    public static func products(for identifiers: some Collection<String>) async throws -> [Product] {
        throw storeError("Product.products(for:)")
    }

    public func purchase() async throws -> PurchaseResult {
        throw storeError("Product.purchase")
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
