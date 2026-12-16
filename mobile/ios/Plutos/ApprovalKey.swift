// The approval key: a P-256 key made inside the Secure Enclave. Its private half
// never leaves the Enclave, and every signature needs Face ID or Touch ID at that
// moment (or the passcode, on a phone without biometrics). There is no software
// fallback: without the Enclave, create() rejects with E_OTHER.
//
// JS reaches it as NativeModules.ApprovalKey (see src/native/approvalKey.ts).
// It rejects with exactly E_CANCELLED, E_INVALIDATED or E_OTHER, and logs nothing.
import Foundation
import LocalAuthentication
import React
import Security

@objc(ApprovalKey)
final class ApprovalKey: NSObject {
  private static let tag = Data("org.plutos.phone.approval".utf8)
  /// Where facts about the current key are kept (never key material): which flag
  /// bound it, and the biometry set at creation, to spot a changed fingerprint or face.
  private static let stateService = "org.plutos.phone.approval.biometry"
  private static let modeAccount = "mode"
  private static let stateAccount = "current"

  // Signing waits for the person; keep that off the main thread and the JS thread.
  private let queue = DispatchQueue(label: "org.plutos.phone.approval")

  @objc static func requiresMainQueueSetup() -> Bool { false }

  @objc(create:reject:)
  func create(_ resolve: @escaping RCTPromiseResolveBlock, reject: @escaping RCTPromiseRejectBlock) {
    queue.async {
      do {
        resolve(try Self.makeKey())
      } catch let failure as Failure {
        reject(failure.code, failure.message, nil)
      } catch {
        reject("E_OTHER", "The approval key could not be made.", nil)
      }
    }
  }

  @objc(sign:reason:resolve:reject:)
  func sign(
    _ message: String, reason: String,
    resolve: @escaping RCTPromiseResolveBlock, reject: @escaping RCTPromiseRejectBlock
  ) {
    queue.async {
      do {
        resolve(try Self.signature(of: message, reason: reason))
      } catch let failure as Failure {
        reject(failure.code, failure.message, nil)
      } catch {
        reject("E_OTHER", "The answer could not be signed.", nil)
      }
    }
  }

  @objc(remove:reject:)
  func remove(_ resolve: @escaping RCTPromiseResolveBlock, reject: @escaping RCTPromiseRejectBlock) {
    queue.async {
      Self.deleteKey()
      resolve(nil)
    }
  }

  // MARK: - The key

  private struct Failure: Error {
    let code: String
    let message: String
    static let cancelled = Failure(code: "E_CANCELLED", message: "The person cancelled.")
    static let invalidated = Failure(code: "E_INVALIDATED", message: "The approval key is gone or no longer valid.")
    static let other = Failure(code: "E_OTHER", message: "The approval key is unavailable.")
  }

  /// Makes a new key, replacing any old one, and returns the base64 of its
  /// 65-byte uncompressed public point.
  private static func makeKey() throws -> String {
    deleteKey()

    let probe = LAContext()
    var probeError: NSError?
    let hasBiometry =
      probe.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &probeError)
      // Locked out still means biometrics are enrolled; the key stays tied to them.
      || (probeError?.domain == LAErrorDomain && probeError?.code == LAError.biometryLockout.rawValue)

    // .biometryCurrentSet: a new fingerprint or face makes the key unusable.
    // .userPresence: the passcode, for phones without biometrics.
    var flags: SecAccessControlCreateFlags = [.privateKeyUsage]
    flags.insert(hasBiometry ? .biometryCurrentSet : .userPresence)

    // WhenPasscodeSet: the key can't exist without a passcode, and iOS deletes it
    // if the passcode is ever turned off.
    guard
      let access = SecAccessControlCreateWithFlags(
        kCFAllocatorDefault, kSecAttrAccessibleWhenPasscodeSetThisDeviceOnly, flags, nil)
    else { throw Failure.other }

    let attributes: [String: Any] = [
      kSecAttrKeyType as String: kSecAttrKeyTypeECSECPrimeRandom,
      kSecAttrKeySizeInBits as String: 256,
      kSecAttrTokenID as String: kSecAttrTokenIDSecureEnclave,
      kSecPrivateKeyAttrs as String: [
        kSecAttrIsPermanent as String: true,
        kSecAttrApplicationTag as String: tag,
        kSecAttrAccessControl as String: access,
      ],
    ]
    // No Secure Enclave (or no passcode set): this fails, and there is no fallback.
    guard let key = SecKeyCreateRandomKey(attributes as CFDictionary, nil),
      let pub = SecKeyCopyPublicKey(key),
      let raw = SecKeyCopyExternalRepresentation(pub, nil) as Data?,
      raw.count == 65, raw.first == 0x04
    else {
      deleteKey()
      throw Failure.other
    }

    saveState(Data((hasBiometry ? "biometry" : "presence").utf8), account: modeAccount)
    if hasBiometry, let state = probe.evaluatedPolicyDomainState {
      saveState(state, account: stateAccount)
    }
    return raw.base64EncodedString()
  }

  /// Signs the UTF-8 message: ECDSA over SHA-256, DER, base64. Shows the system
  /// prompt with the reason.
  private static func signature(of message: String, reason: String) throws -> String {
    // A key bound to an older fingerprint or face, or made while a passcode that
    // is now gone was set, can never sign again: say so before showing a prompt
    // that cannot succeed.
    if biometrySetChanged() || passcodeRemoved() { throw Failure.invalidated }

    let context = LAContext()
    // The question's summary can be empty; the prompt needs some words.
    let trimmed = reason.trimmingCharacters(in: .whitespacesAndNewlines)
    context.localizedReason = trimmed.isEmpty ? "Confirm it's you" : reason
    if loadState(account: modeAccount) == Data("biometry".utf8) {
      // No "Enter Password" button: a biometry-bound key cannot use the passcode.
      // A passcode-only (.userPresence) key keeps the system default.
      context.localizedFallbackTitle = ""
    }
    context.touchIDAuthenticationAllowableReuseDuration = 0

    let query: [String: Any] = [
      kSecClass as String: kSecClassKey,
      kSecAttrKeyClass as String: kSecAttrKeyClassPrivate,
      kSecAttrKeyType as String: kSecAttrKeyTypeECSECPrimeRandom,
      kSecAttrApplicationTag as String: tag,
      kSecAttrTokenID as String: kSecAttrTokenIDSecureEnclave,
      kSecReturnRef as String: true,
      kSecUseAuthenticationContext as String: context,
    ]
    var item: CFTypeRef?
    let status = SecItemCopyMatching(query as CFDictionary, &item)
    guard status == errSecSuccess else {
      throw failure(for: NSError(domain: NSOSStatusErrorDomain, code: Int(status)))
    }
    guard let found = item, CFGetTypeID(found) == SecKeyGetTypeID() else { throw Failure.other }
    let key = found as! SecKey

    var cfError: Unmanaged<CFError>?
    guard
      let sig = SecKeyCreateSignature(
        key, .ecdsaSignatureMessageX962SHA256, Data(message.utf8) as CFData, &cfError) as Data?
    else {
      let error = cfError?.takeRetainedValue() as Error?
      throw failure(for: error as NSError?)
    }
    return sig.base64EncodedString()
  }

  private static func failure(for error: NSError?) -> Failure {
    guard let error else { return biometrySetChanged() ? .invalidated : .other }
    if error.domain == LAErrorDomain {
      switch LAError.Code(rawValue: error.code) {
      case .userCancel?, .appCancel?: return .cancelled
      case .passcodeNotSet?: return .invalidated
      default: break
      }
    } else if error.domain == NSOSStatusErrorDomain {
      switch OSStatus(error.code) {
      case errSecUserCanceled: return .cancelled
      case errSecItemNotFound: return .invalidated
      default: break
      }
    }
    // Whatever iOS calls it (errSecAuthFailed, an LAError, a CryptoTokenKit
    // error), a changed biometry set means this key is gone for good.
    return biometrySetChanged() ? .invalidated : .other
  }

  // MARK: - Keychain housekeeping

  private static func deleteKey() {
    let query: [String: Any] = [
      kSecClass as String: kSecClassKey,
      kSecAttrApplicationTag as String: tag,
    ]
    SecItemDelete(query as CFDictionary)
    // Both state items (mode and biometry set) share the service.
    let state: [String: Any] = [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: stateService,
    ]
    SecItemDelete(state as CFDictionary)
  }

  /// True when the key was bound to a biometry set and today's set differs.
  private static func biometrySetChanged() -> Bool {
    guard let saved = loadState(account: stateAccount) else { return false }
    let context = LAContext()
    var error: NSError?
    _ = context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &error)
    guard let now = context.evaluatedPolicyDomainState else {
      // Biometrics were turned off or all removed: the bound key cannot be used again.
      // So does a removed passcode (iOS deletes the key with it). A lockout also
      // leaves no state, but the set has not changed.
      return error?.domain == LAErrorDomain
        && (error?.code == LAError.biometryNotEnrolled.rawValue
          || error?.code == LAError.passcodeNotSet.rawValue)
    }
    return now != saved
  }

  /// True when the phone no longer has a passcode: the key went with it.
  private static func passcodeRemoved() -> Bool {
    var error: NSError?
    if LAContext().canEvaluatePolicy(.deviceOwnerAuthentication, error: &error) { return false }
    return error?.domain == LAErrorDomain && error?.code == LAError.passcodeNotSet.rawValue
  }

  private static func stateQuery(_ account: String) -> [String: Any] {
    [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: stateService,
      kSecAttrAccount as String: account,
    ]
  }

  private static func saveState(_ value: Data, account: String) {
    var add = stateQuery(account)
    add[kSecValueData as String] = value
    add[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
    SecItemDelete(stateQuery(account) as CFDictionary)
    SecItemAdd(add as CFDictionary, nil)
  }

  private static func loadState(account: String) -> Data? {
    var query = stateQuery(account)
    query[kSecReturnData as String] = true
    query[kSecMatchLimit as String] = kSecMatchLimitOne
    var item: CFTypeRef?
    guard SecItemCopyMatching(query as CFDictionary, &item) == errSecSuccess else { return nil }
    return item as? Data
  }
}
