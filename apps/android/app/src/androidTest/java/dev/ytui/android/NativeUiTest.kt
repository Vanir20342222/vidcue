package dev.ytui.android

import androidx.compose.ui.graphics.toPixelMap
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.text.TextLayoutResult
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.UiDevice
import java.util.concurrent.atomic.AtomicBoolean
import org.json.JSONObject
import org.junit.*
import org.junit.runner.RunWith

/** These checks exercise the actual Android UI, not Rust's headless egui frames. */
@RunWith(AndroidJUnit4::class)
@OptIn(androidx.compose.ui.test.ExperimentalTestApi::class)
class NativeUiTest {
    @get:Rule
    val compose = createEmptyComposeRule(effectContext = kotlinx.coroutines.Dispatchers.Main)
    @get:Rule
    val notifications =
        androidx.test.rule.GrantPermissionRule.grant(
            *if (android.os.Build.VERSION.SDK_INT >= 33)
                arrayOf("android.permission.POST_NOTIFICATIONS")
            else emptyArray()
        )
    private lateinit var scenario: ActivityScenario<RustActivity>
    private lateinit var original: JSONObject

    @Before
    fun launch() {
        original =
            JSONObject(NativeBridge.request(json("op" to "settings").toString()))
                .getJSONObject("data")
        scenario = RuntimeTest.launchOffline()
        compose.waitUntil(10_000) {
            compose
                .onAllNodes(
                    hasTestTag("app-background") and
                        SemanticsMatcher.expectValue(SemanticsProperties.StateDescription, "Ready")
                )
                .fetchSemanticsNodes()
                .isNotEmpty()
        }
        Assert.assertFalse(
            "A system ANR dialog is covering the app",
            UiDevice.getInstance(InstrumentationRegistry.getInstrumentation())
                .hasObject(androidx.test.uiautomator.By.res("android", "aerr_close")),
        )
    }

    @After
    fun close() {
        scenario.close()
        NativeBridge.request(json("op" to "save_settings", "config" to original).toString())
        MediaBridge.execute(json("op" to "settings", "config" to original).toString())
    }

    @Test
    fun realKeyboardAndSettingsTextFieldsAcceptInput() {
        // Search opens from the page header; the field takes focus and raises the keyboard.
        compose.onNodeWithTag("search-button").performClick()
        val ime = AtomicBoolean()
        compose.waitUntil(10_000) {
            scenario.onActivity {
                ime.set(
                    ViewCompat.getRootWindowInsets(it.window.decorView)
                        ?.isVisible(WindowInsetsCompat.Type.ime()) == true
                )
            }
            ime.get()
        }
        // Insets report the keyboard as soon as its slide-in starts. Samsung Keyboard on a
        // Galaxy Tab S9 is still binding its input session then and kept only the first key
        // typed ~170 ms later. Type once the keyboard has stopped moving.
        var settled = 0
        var lastHeight = -1
        compose.waitUntil(10_000) {
            var height = 0
            scenario.onActivity {
                height =
                    ViewCompat.getRootWindowInsets(it.window.decorView)
                        ?.getInsets(WindowInsetsCompat.Type.ime())
                        ?.bottom ?: 0
            }
            settled = if (height > 0 && height == lastHeight) settled + 1 else 0
            lastHeight = height
            if (settled < 3) Thread.sleep(150)
            settled >= 3
        }
        UiDevice.getInstance(InstrumentationRegistry.getInstrumentation())
            .executeShellCommand("input text tablet-input")
        // `input text` returns once its key events are queued, not delivered.
        compose.waitUntil(5_000) {
            compose
                .onAllNodes(hasTestTag("search-field") and hasText("tablet-input", substring = true))
                .fetchSemanticsNodes()
                .isNotEmpty()
        }
        compose.onNodeWithTag("search-field").assertTextContains("tablet-input")
        compose.onNodeWithTag("search-field").performTextInput(" Grüße")
        compose.onNodeWithTag("search-field").assertTextContains("tablet-input Grüße")
        compose.onNodeWithTag("app-toolbar").assertDoesNotExist()
        captureSettled("native-search.png")
        UiDevice.getInstance(InstrumentationRegistry.getInstrumentation()).pressBack()
        compose.onNodeWithTag("search-field").assertIsDisplayed()
        compose.onNodeWithTag("app-toolbar").assertDoesNotExist()
        compose.onNodeWithContentDescription("Leave search").performClick()
        awaitBrowsingHeader("keyboard-exit")
        compose.onNodeWithTag("settings-button").performClick()
        compose.onNodeWithTag("settings-Network").performClick()
        compose
            .onNodeWithTag("proxy-field")
            .performScrollTo()
            .performTextInput("http://127.0.0.1:8080")
        compose.onNodeWithTag("proxy-field").assertTextContains("http://127.0.0.1:8080")
        // Do not apply a proxy: this test verifies actual editing, not networking.
    }

    @Test
    fun everySharedThemeChangesThePaintedNativeUiAndPersists() {
        val themes =
            JSONObject(NativeBridge.request(json("op" to "themes").toString())).getJSONArray("data")
        // Every palette is checked for contrast by the theme matrix test; the full repaint and
        // persistence round trip runs for a representative sample to keep the suite short.
        for ((index, theme) in representativeThemes(themes).withIndex()) {
            compose.onNodeWithTag("settings-button").performClick()
            compose.onNodeWithTag("settings-Appearance").performClick()
            compose.onNodeWithTag("theme-selector").performClick()
            compose.onNodeWithTag("theme-$theme").performScrollTo().performClick()
            compose.waitUntil(10_000) {
                compose.onAllNodes(hasText("Theme") and hasText(themeLabel(theme))).fetchSemanticsNodes().isNotEmpty()
            }
            compose.onNodeWithTag("settings-back").performClick()
            compose.onNodeWithContentDescription("Close").performClick()
            compose.waitForIdle()
            val dark =
                InstrumentationRegistry.getInstrumentation()
                    .targetContext
                    .resources
                    .configuration
                    .uiMode and android.content.res.Configuration.UI_MODE_NIGHT_MASK ==
                    android.content.res.Configuration.UI_MODE_NIGHT_YES
            val palette =
                JSONObject(NativeBridge.request(json("op" to "theme", "dark" to dark).toString()))
                    .getJSONObject("data")
            val expectedColor =
                palette.color("background", androidx.compose.ui.graphics.Color.Black)
            val actual = compose.onNodeWithTag("app-background").captureToImage().toPixelMap()[0, 0]
            Assert.assertEquals(expectedColor.red, actual.red, 0.03f)
            Assert.assertEquals(expectedColor.green, actual.green, 0.03f)
            Assert.assertEquals(expectedColor.blue, actual.blue, 0.03f)
            val layouts = mutableListOf<TextLayoutResult>()
            compose.onNodeWithTag("feed-heading").performSemanticsAction(
                SemanticsActions.GetTextLayoutResult
            ) {
                it(layouts)
            }
            Assert.assertTrue("The feed heading should expose a text layout", layouts.isNotEmpty())
            val textColor = layouts.single().layoutInput.style.color
            val ink = palette.color("text", androidx.compose.ui.graphics.Color.White)
            Assert.assertEquals(ink.red, textColor.red, 0.03f)
            Assert.assertEquals(ink.green, textColor.green, 0.03f)
            Assert.assertEquals(ink.blue, textColor.blue, 0.03f)
            val saved =
                JSONObject(NativeBridge.request(json("op" to "settings").toString()))
                    .getJSONObject("data")
            Assert.assertEquals(theme, saved.getString("theme"))
            captureSettled("native-theme-$index.png")
        }
    }

    @Test
    fun importedPaletteWithBuiltInNameKeepsItsOwnPaint() {
        val file =
            java.io.File(
                InstrumentationRegistry.getInstrumentation().targetContext.filesDir,
                "palette.json",
            )
        val previous = if (file.isFile) file.readBytes() else null
        try {
            val document =
                JSONObject(NativeBridge.request(json("op" to "theme", "dark" to true).toString()))
                    .getJSONObject("data")
                    .put("name", "vidcue-dark")
                    .put("source", "synthetic imported palette")
                    .put("background", org.json.JSONArray(listOf(12, 20, 50)))
                    .put("surface", org.json.JSONArray(listOf(20, 32, 60)))
                    .put("text", org.json.JSONArray(listOf(230, 240, 250)))
                    .put("light", false)
            val imported =
                JSONObject(
                    NativeBridge.request(
                        json("op" to "import_theme", "text" to document.toString()).toString()
                    )
                )
            Assert.assertTrue("Synthetic palette import must succeed", imported.optBoolean("ok"))
            scenario.onActivity {
                androidx.lifecycle.ViewModelProvider(it)[YtuiViewModel::class.java].updateConfig(
                    false
                ) { config ->
                    config.put("theme", "custom")
                }
            }
            compose.waitUntil(10_000) {
                val color =
                    compose.onNodeWithTag("app-background").captureToImage().toPixelMap()[0, 0]
                kotlin.math.abs(color.blue - 50f / 255f) < 0.02f &&
                    kotlin.math.abs(color.red - 12f / 255f) < 0.02f
            }
            captureSettled("restyle-imported-dark-name.png")
        } finally {
            NativeBridge.request(json("op" to "save_settings", "config" to original).toString())
            if (previous != null) file.writeBytes(previous)
            else if (file.isFile) Assert.assertTrue(file.delete())
        }
    }

    @Test
    fun accountRequiredFeedOffersReachableSignInAndCookieImport() {
        Assume.assumeFalse(
            "Uses a disposable disconnected app",
            JSONObject(NativeBridge.request(json("op" to "account").toString()))
                .getJSONObject("data")
                .optBoolean("connected"),
        )
        // Signed out, the app no longer lists account-only feeds; one opened anyway (a stale link
        // or a session that expired) must still lead to sign-in and session import.
        scenario.onActivity {
            androidx.lifecycle.ViewModelProvider(it)[YtuiViewModel::class.java].navigate(1, "Subscriptions")
        }
        compose.waitUntil(10_000) {
            compose.onAllNodesWithTag("feed-account-action").fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithText("Sign in to see this").assertIsDisplayed()
        compose.onNodeWithTag("feed-account-action").performClick()
        // Session import is folded under "Other ways to sign in".
        compose.onNodeWithTag("account-other-ways").performScrollTo().performClick()
        compose.onNodeWithTag("account-import").performScrollTo().assertIsDisplayed()
        captureSettled("native-account.png")
        compose
            .onNodeWithTag("cookie-header-field")
            .performScrollTo()
            .performTextInput("synthetic-not-an-import")
        compose.onNodeWithTag("cookie-header-field").assertIsFocused()
        UiDevice.getInstance(InstrumentationRegistry.getInstrumentation()).pressBack()
        compose.onNodeWithTag("account-sign-in").performScrollTo().performClick()
        // The native account card comes first; Continue opens the provider page.
        compose.waitUntil(10_000) {
            compose
                .onAllNodesWithTag("sign-in-continue")
                .fetchSemanticsNodes(atLeastOneRootRequired = false)
                .isNotEmpty()
        }
        compose.onNodeWithTag("sign-in-card").assertIsDisplayed()
        compose.onNodeWithTag("sign-in-continue").performScrollTo().performClick()
        compose.waitUntil(10_000) {
            compose
                .onAllNodesWithTag("sign-in-complete")
                .fetchSemanticsNodes(atLeastOneRootRequired = false)
                .isNotEmpty()
        }
        compose.onNodeWithTag("sign-in-cancel").assertIsDisplayed().performClick()
        compose.waitUntil(10_000) {
            compose
                .onAllNodesWithTag("account-import")
                .fetchSemanticsNodes(atLeastOneRootRequired = false)
                .isNotEmpty()
        }
        Assert.assertFalse(
            JSONObject(NativeBridge.request(json("op" to "account").toString()))
                .getJSONObject("data")
                .optBoolean("connected")
        )
    }

    @Test
    fun pastedPlaylistAndMusicUrlsKeepTheirProviderIntent() {
        scenario.onActivity {
            val vm = androidx.lifecycle.ViewModelProvider(it)[YtuiViewModel::class.java]
            vm.chooseTab(0)
            val playlist = vm.linked("https://music.youtube.com/playlist?list=PLfixture")
            Assert.assertTrue(playlist.collection)
            Assert.assertTrue(playlist.musicSource)
            Assert.assertEquals("VLPLfixture", playlist.collectionId)
            Assert.assertEquals(
                "VLPLfixture",
                MediaCard(
                        json(
                            "kind" to "playlist",
                            "id" to "PLfixture",
                            "browse_id" to "VLPLfixture",
                        )
                    )
                    .collectionId,
            )
            Assert.assertFalse(
                vm.linked("https://music.youtube.com/watch?v=fixture&list=PLfixture").collection
            )
            Assert.assertTrue(vm.linked("https://music.youtube.com/watch?v=fixture").audio)
            Assert.assertFalse(vm.linked("https://youtube.com/playlist?list=").collection)
            Assert.assertFalse(
                vm.linked("https://media.invalid/playlist?list=PLfixture").collection
            )
        }
    }

    @Test
    fun musicShelvesLoadMoreAutomaticallyNearTheBottom() {
        checkMusicAutoLoad(shelves = true)
    }

    @Test
    fun musicSearchLoadsMoreAutomaticallyNearTheBottom() {
        checkMusicAutoLoad(shelves = false)
    }

    private fun checkMusicAutoLoad(shelves: Boolean) {
        val reference = java.util.concurrent.atomic.AtomicReference<YtuiViewModel>()
        val cards =
            (0 until 60).map { index ->
                MediaCard(
                    json(
                        "title" to "Music result $index",
                        "url" to "https://media.invalid/music-$index",
                        "kind" to "song",
                        "section" to "Section ${index / 6}",
                    )
                )
            }
        scenario.onActivity {
            val vm = androidx.lifecycle.ViewModelProvider(it)[YtuiViewModel::class.java]
            reference.set(vm)
            vm.chooseTab(2)
            vm.feeds[2].value =
                FeedState(
                    // "All" music search is grouped (a few results per kind, "Show all" opens
                    // the kind); a filtered search is the long list that pages as it scrolls.
                    request =
                        if (shelves) "Home"
                        else SearchRequests.request(2, "fixture music", "Songs"),
                    cards = cards,
                    // Rejected locally by the provider before HTTP; no real account/feed.
                    continuation = "fixture:invalid-endpoint",
                    generation = 500,
                )
        }
        compose.waitForIdle()
        Assert.assertEquals(
            "Do not fetch far from the end",
            500L,
            reference.get().feeds[2].value.generation,
        )
        compose.onNodeWithText("Load more").assertDoesNotExist()
        // Ten shelves have twenty lazy items despite containing sixty songs.
        compose.onNodeWithTag("feed-list").performScrollToIndex(if (shelves) 19 else 59)
        compose.waitUntil(10_000) { reference.get().feeds[2].value.failedAppend }
        val failed = reference.get().feeds[2].value
        Assert.assertEquals(501L, failed.generation)
        Assert.assertTrue(failed.error.orEmpty().contains("Invalid continuation endpoint"))
        Assert.assertEquals(cards.map { it.key }, failed.cards.map { it.key })
        compose.waitForIdle()
        android.os.SystemClock.sleep(600)
        Assert.assertEquals(
            "Failed continuation must wait for explicit retry",
            501L,
            reference.get().feeds[2].value.generation,
        )
    }

    @Test
    fun continuationFailureDoesNotTriggerAnImmediateScrollRetry() {
        val reference = java.util.concurrent.atomic.AtomicReference<YtuiViewModel>()
        scenario.onActivity {
            val vm = androidx.lifecycle.ViewModelProvider(it)[YtuiViewModel::class.java]
            reference.set(vm)
            vm.feeds[1].value =
                FeedState(
                    cards =
                        listOf(
                            MediaCard(
                                json(
                                    "title" to "Retained result",
                                    "url" to "https://media.invalid/retained",
                                )
                            )
                        ),
                    continuation = "fixture:invalid-endpoint",
                    error = "Service cooldown",
                    generation = 500,
                    failedAppend = true,
                )
        }
        compose.waitForIdle()
        android.os.SystemClock.sleep(600)
        Assert.assertEquals(500L, reference.get().feeds[1].value.generation)
        Assert.assertEquals("Retained result", reference.get().feeds[1].value.cards.single().title)
        // If a prefetch accidentally runs, the synthetic endpoint is rejected
        // before any HTTP request; no public provider is contacted by this test.
    }

    @Test
    fun searchAndFilterGeometryStaysUsableInPortraitAndLandscape() {
        val device = UiDevice.getInstance(InstrumentationRegistry.getInstrumentation())
        val density =
            InstrumentationRegistry.getInstrumentation()
                .targetContext
                .resources
                .displayMetrics
                .density
        fun chipBounds(tags: List<String>) {
            val heights =
                tags.map { tag ->
                    val bounds =
                        compose
                            .onNodeWithTag(tag)
                            .assertIsDisplayed()
                            .fetchSemanticsNode()
                            .boundsInRoot
                    Assert.assertTrue(
                        "$tag must have a 48dp visible/touch height: ${bounds.height / density}",
                        bounds.height + 1f >= 48f * density,
                    )
                    bounds.height
                }
            Assert.assertTrue(
                "Chips in one row must have the same height",
                heights.max() - heights.min() <= 1f,
            )
        }
        try {
            for (wide in listOf(false, true)) {
                if (wide) device.setOrientationLeft() else device.setOrientationNatural()
                compose.waitForIdle()
                compose.onNodeWithTag("tab-1").performClick()
                compose.onNodeWithTag("search-button").performClick()
                val pane = compose.onNodeWithTag("browse-pane").fetchSemanticsNode().boundsInRoot
                // The search row (back arrow and field) is capped and centred as one unit.
                val search = compose.onNodeWithTag("search-row").fetchSemanticsNode().boundsInRoot
                val expected = kotlin.math.min(pane.width - 16f * density, 720f * density)
                Assert.assertEquals(
                    "Search must be capped on wide screens and fill narrow screens",
                    expected,
                    search.width,
                    2f,
                )
                Assert.assertEquals(
                    "Search must stay centered in its pane",
                    pane.center.x,
                    search.center.x,
                    2f,
                )
                compose.onNodeWithContentDescription("Leave search").performClick()
                chipBounds(listOf("source-Home", "category-All", "category-Discover"))
                compose.onNodeWithTag("tab-0").performClick()
                // The overview has tiles instead of chips; a section shows the chip row.
                compose.onNodeWithTag("library-entry-Downloads").performClick()
                chipBounds(listOf("library-Offline", "library-Playlists", "library-Favorites", "library-History"))
            }
        } finally {
            device.setOrientationNatural()
            device.unfreezeRotation()
        }
    }

    @Test
    fun wideLayoutKeepsTabsSettingsAndPlayerPanelsReachable() {
        val device = UiDevice.getInstance(InstrumentationRegistry.getInstrumentation())
        try {
            device.setOrientationLeft()
            compose.waitForIdle()
            for (index in listOf(0, 1, 2, 3)) {
                compose.onNodeWithTag("tab-$index").performClick()
                if (index == 3 || index == 0)
                    captureSettled(
                        if (index == 3) "restyle-radio-empty.png" else "restyle-downloads.png"
                    )
                compose.onNodeWithTag("settings-button").assertIsDisplayed()
                if (index == 0) compose.onNodeWithTag("add-download").assertIsDisplayed()
                else compose.onNodeWithTag("search-button").assertIsDisplayed()
            }
            // Lyrics opens from the player only; the rest are rows of the You sheet.
            for (label in listOf("Playback queue", "History", "Sleep timer", "About")) {
                compose.onNodeWithTag("settings-button").performClick()
                compose.onNodeWithText(label).performScrollTo().performClick()
                captureSettled("restyle-panel-${label.lowercase().replace(" ", "-")}.png")
                compose.onNodeWithContentDescription("Close").assertIsDisplayed().performClick()
            }
            captureSettled("native-tablet.png")
        } finally {
            device.setOrientationNatural()
            device.unfreezeRotation()
        }
    }

    @Test
    fun focusedSearchBackRestoresHeaderWithoutLeavingTheActivity() {
        val device = UiDevice.getInstance(InstrumentationRegistry.getInstrumentation())
        val previous =
            device.executeShellCommand("settings get secure show_ime_with_hard_keyboard").trim()
        try {
            // On hardware-keyboard emulators, focus must also work without a soft IME.
            device.executeShellCommand("settings put secure show_ime_with_hard_keyboard 0")
            compose.onNodeWithTag("search-button").performClick()
            compose.onNodeWithTag("search-field").performTextInput("retained query")
            compose.onNodeWithTag("app-toolbar").assertDoesNotExist()
            captureSettled("restyle-fidelity-focused-search.png")
            val keyboardShowing = AtomicBoolean()
            // A fresh emulator can show the IME a moment after focus despite the
            // hardware-keyboard setting; let it settle so Back is counted right.
            runCatching {
                compose.waitUntil(3_000) {
                    scenario.onActivity {
                        keyboardShowing.set(
                            ViewCompat.getRootWindowInsets(it.window.decorView)
                                ?.isVisible(WindowInsetsCompat.Type.ime()) == true
                        )
                    }
                    keyboardShowing.get()
                }
            }
            device.pressBack()
            if (keyboardShowing.get()) {
                compose.waitUntil(10_000) {
                    scenario.onActivity {
                        keyboardShowing.set(
                            ViewCompat.getRootWindowInsets(it.window.decorView)
                                ?.isVisible(WindowInsetsCompat.Type.ime()) == true
                        )
                    }
                    !keyboardShowing.get()
                }
                compose.onNodeWithTag("app-toolbar").assertDoesNotExist()
                captureSettled("restyle-fidelity-search-ime-dismissed.png")
                device.pressBack()
            }
            awaitBrowsingHeader("hardware-back-exit")
            // Reopening search brings back the unsubmitted text.
            compose.onNodeWithTag("search-button").performClick()
            compose.onNodeWithTag("search-field").assertTextContains("retained query")
            Assert.assertEquals(androidx.lifecycle.Lifecycle.State.RESUMED, scenario.state)
            captureSettled("restyle-fidelity-search-return.png")
        } finally {
            if (previous == "null")
                device.executeShellCommand("settings delete secure show_ime_with_hard_keyboard")
            else
                device.executeShellCommand(
                    "settings put secure show_ime_with_hard_keyboard $previous"
                )
        }
    }

    private fun awaitBrowsingHeader(stage: String) {
        try {
            // Leaving search closes the field and returns focus to the page.
            compose.onNodeWithTag("search-field").assertDoesNotExist()
            compose.onNodeWithTag("feed-list").assertIsFocused()
            compose.waitUntil(10_000) {
                compose.onAllNodesWithTag("app-toolbar").fetchSemanticsNodes().isNotEmpty()
            }
        } catch (error: Throwable) {
            captureSettled("restyle-fidelity-search-$stage-failed.png")
            val focus =
                runCatching {
                        compose
                            .onNodeWithTag("search-field")
                            .fetchSemanticsNode()
                            .config
                            .getOrNull(SemanticsProperties.Focused)
                    }
                    .getOrNull()
            scenario.onActivity {
                val vm = androidx.lifecycle.ViewModelProvider(it)[YtuiViewModel::class.java]
                val request = vm.feeds[vm.tab.value].value.request
                android.util.Log.i(
                    "SearchEvidence",
                    "stage=$stage focused=$focus " +
                        "requestKeys=${(request as? JSONObject)?.keys()?.asSequence()?.toList()} " +
                        "stringRequest=${request is String}",
                )
            }
            throw error
        }
    }

    private fun captureSettled(filename: String) {
        compose.waitForIdle()
        InstrumentationRegistry.getInstrumentation().uiAutomation.waitForIdle(300, 3000)
        MediaRuntimeTest.capture(filename)
    }
}
