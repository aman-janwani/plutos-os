package org.plutos.phone

import android.os.Build
import android.security.keystore.KeyInfo
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.StrongBoxUnavailableException
import android.util.Base64
import androidx.biometric.BiometricManager.Authenticators
import androidx.biometric.BiometricPrompt
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
import com.facebook.react.bridge.Promise
import com.facebook.react.bridge.ReactApplicationContext
import com.facebook.react.bridge.ReactContextBaseJavaModule
import com.facebook.react.bridge.ReactMethod
import com.facebook.react.bridge.UiThreadUtil
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.PrivateKey
import java.security.ProviderException
import java.security.Signature
import java.security.spec.ECGenParameterSpec
import java.util.concurrent.atomic.AtomicBoolean

/**
 * The approval key: a P-256 key made inside the Android Keystore (StrongBox where
 * present). Its private half never leaves the Keystore, and every signature needs
 * the fingerprint, face or device credential at that moment (no time window).
 * There is no software fallback: a key that is not in secure hardware is deleted
 * and create() rejects with E_OTHER. The one exception is the CI emulator, whose
 * Keystore is software only; see allowSoftwareKeyForE2e.
 *
 * JS reaches it as NativeModules.ApprovalKey (see src/native/approvalKey.ts). It
 * rejects with exactly E_CANCELLED, E_INVALIDATED or E_OTHER, and logs nothing.
 */
class ApprovalKeyModule(context: ReactApplicationContext) : ReactContextBaseJavaModule(context) {

  override fun getName() = NAME

  /** Makes a new key, replacing any old one; resolves the base64 of its 65-byte public point. */
  @ReactMethod
  fun create(promise: Promise) {
    try {
      promise.resolve(makeKey())
    } catch (e: Exception) {
      deleteKey()
      promise.reject(E_OTHER, "The approval key could not be made.")
    }
  }

  /** Signs the UTF-8 message (ECDSA over SHA-256, DER, base64) after the system prompt. */
  @ReactMethod
  fun sign(message: String, reason: String, promise: Promise) {
    val activity = reactApplicationContext.currentActivity as? FragmentActivity
    if (activity == null) {
      promise.reject(E_OTHER, "There is no screen to ask on.")
      return
    }
    val signature: Signature
    try {
      val key = keyStore().getKey(ALIAS, null) as? PrivateKey
      if (key == null) {
        promise.reject(E_INVALIDATED, "There is no approval key.")
        return
      }
      signature = Signature.getInstance("SHA256withECDSA")
      signature.initSign(key)
    } catch (e: KeyPermanentlyInvalidatedException) {
      promise.reject(E_INVALIDATED, "The approval key is no longer valid.")
      return
    } catch (e: Exception) {
      promise.reject(E_OTHER, "The approval key is unavailable.")
      return
    }

    val settled = AtomicBoolean(false)
    fun settle(block: () -> Unit) {
      if (settled.compareAndSet(false, true)) block()
    }
    val callback =
        object : BiometricPrompt.AuthenticationCallback() {
          override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
            settle {
              try {
                val s = result.cryptoObject?.signature ?: throw IllegalStateException()
                s.update(message.toByteArray(Charsets.UTF_8))
                promise.resolve(Base64.encodeToString(s.sign(), Base64.NO_WRAP))
              } catch (e: KeyPermanentlyInvalidatedException) {
                promise.reject(E_INVALIDATED, "The approval key is no longer valid.")
              } catch (e: Exception) {
                promise.reject(E_OTHER, "The answer could not be signed.")
              }
            }
          }

          override fun onAuthenticationError(errorCode: Int, errString: CharSequence) {
            settle {
              when (errorCode) {
                BiometricPrompt.ERROR_USER_CANCELED,
                BiometricPrompt.ERROR_NEGATIVE_BUTTON,
                BiometricPrompt.ERROR_CANCELED -> promise.reject(E_CANCELLED, "The person cancelled.")
                else -> promise.reject(E_OTHER, "The approval key is unavailable.")
              }
            }
          }
          // onAuthenticationFailed (a finger or face that did not match) keeps the prompt up.
        }

    // BiometricPrompt needs the UI thread and a FragmentActivity (ReactActivity is one).
    UiThreadUtil.runOnUiThread {
      try {
        // build() throws on an empty title, so the title is fixed and the question,
        // which may be empty, goes in the description. Inside the try: any failure rejects.
        val info =
            BiometricPrompt.PromptInfo.Builder().setTitle(PROMPT_TITLE).apply {
              if (reason.isNotBlank()) setDescription(reason)
              if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                setAllowedAuthenticators(Authenticators.BIOMETRIC_STRONG or Authenticators.DEVICE_CREDENTIAL)
              } else {
                // Before Android 11 a per-use key can only be unlocked by a strong biometric.
                setAllowedAuthenticators(Authenticators.BIOMETRIC_STRONG)
                setNegativeButtonText("Cancel")
              }
            }.build()
        BiometricPrompt(activity, ContextCompat.getMainExecutor(activity), callback)
            .authenticate(info, BiometricPrompt.CryptoObject(signature))
      } catch (e: Exception) {
        settle { promise.reject(E_OTHER, "The approval key is unavailable.") }
      }
    }
  }

  @ReactMethod
  fun remove(promise: Promise) {
    deleteKey()
    promise.resolve(null)
  }

  private fun makeKey(): String {
    deleteKey()
    val pair =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
          try {
            generate(strongBox = true)
          } catch (e: ProviderException) {
            if (e !is StrongBoxUnavailableException) throw e
            generate(strongBox = false)
          }
        } else {
          generate(strongBox = false)
        }

    // Refuse a key the Keystore kept in software (an emulator, a broken phone).
    val info = KeyFactory.getInstance(pair.private.algorithm, KEYSTORE).getKeySpec(pair.private, KeyInfo::class.java)
    if (!inSecureHardware(info) && !allowSoftwareKeyForE2e()) throw IllegalStateException("not in secure hardware")

    // X.509 SubjectPublicKeyInfo for P-256 is a 26-byte header and the 65-byte point.
    val spki = pair.public.encoded
    if (spki.size != SPKI_SIZE || spki[SPKI_SIZE - POINT_SIZE] != 0x04.toByte()) {
      throw IllegalStateException("unexpected public key encoding")
    }
    return Base64.encodeToString(spki.copyOfRange(SPKI_SIZE - POINT_SIZE, SPKI_SIZE), Base64.NO_WRAP)
  }

  private fun generate(strongBox: Boolean): java.security.KeyPair {
    val spec =
        KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_SIGN)
            .setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1"))
            .setDigests(KeyProperties.DIGEST_SHA256)
            .setUserAuthenticationRequired(true)
            .setInvalidatedByBiometricEnrollment(true)
            .apply {
              if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                // 0 seconds: every single use needs the person.
                setUserAuthenticationParameters(
                    0, KeyProperties.AUTH_BIOMETRIC_STRONG or KeyProperties.AUTH_DEVICE_CREDENTIAL)
              } else {
                // The pre-Android 11 way to say "every use": no validity window.
                @Suppress("DEPRECATION") setUserAuthenticationValidityDurationSeconds(-1)
              }
              if (strongBox && Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) setIsStrongBoxBacked(true)
            }
            .build()
    val generator = KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, KEYSTORE)
    generator.initialize(spec)
    return generator.generateKeyPair()
  }

  private fun inSecureHardware(info: KeyInfo): Boolean =
      if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
        info.securityLevel == KeyProperties.SECURITY_LEVEL_TRUSTED_ENVIRONMENT ||
            info.securityLevel == KeyProperties.SECURITY_LEVEL_STRONGBOX ||
            info.securityLevel == KeyProperties.SECURITY_LEVEL_UNKNOWN_SECURE
      } else {
        @Suppress("DEPRECATION") info.isInsideSecureHardware
      }

  /**
   * True only on the CI emulator, whose Keystore keeps keys in software: a debug
   * build AND the system property debug.plutos.e2e set to "1" (e2e/ci-flows.sh
   * sets it with adb). Release builds never take this path: BuildConfig.DEBUG is
   * a compile-time false there, so a release app always refuses a software key,
   * whatever the phone's properties say. A software key would let anyone with the
   * phone's files sign answers without the person, which defeats the approval key.
   *
   * The property is read by running `getprop` (a public, stable command any app
   * may run) rather than by reflection on the hidden android.os.SystemProperties,
   * which newer Android versions may block.
   */
  private fun allowSoftwareKeyForE2e(): Boolean {
    if (!BuildConfig.DEBUG) return false
    return try {
      val p = ProcessBuilder("getprop", E2E_PROPERTY).redirectErrorStream(true).start()
      val value = p.inputStream.bufferedReader().use { it.readText() }.trim()
      p.waitFor()
      value == "1"
    } catch (e: Exception) {
      false
    }
  }

  private fun keyStore(): KeyStore = KeyStore.getInstance(KEYSTORE).apply { load(null) }

  private fun deleteKey() {
    try {
      val ks = keyStore()
      if (ks.containsAlias(ALIAS)) ks.deleteEntry(ALIAS)
    } catch (e: Exception) {
      // Nothing to remove, or the Keystore is unreachable; either way there is no key to use.
    }
  }

  companion object {
    const val NAME = "ApprovalKey"
    private const val KEYSTORE = "AndroidKeyStore"
    private const val ALIAS = "org.plutos.phone.approval"
    private const val SPKI_SIZE = 91
    private const val POINT_SIZE = 65
    private const val E_CANCELLED = "E_CANCELLED"
    private const val E_INVALIDATED = "E_INVALIDATED"
    private const val E_OTHER = "E_OTHER"
    private const val PROMPT_TITLE = "Confirm it's you"
    private const val E2E_PROPERTY = "debug.plutos.e2e"
  }
}
