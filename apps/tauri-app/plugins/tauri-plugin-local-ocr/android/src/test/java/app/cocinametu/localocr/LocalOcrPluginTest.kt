package app.cocinametu.localocr

import androidx.exifinterface.media.ExifInterface
import org.junit.Assert.assertEquals
import org.junit.Test

class LocalOcrPluginTest {
    @Test
    fun exifOrientationMapsAllFourStandardOrientations() {
        assertEquals(0, exifOrientationToDegrees(ExifInterface.ORIENTATION_NORMAL))
        assertEquals(90, exifOrientationToDegrees(ExifInterface.ORIENTATION_ROTATE_90))
        assertEquals(180, exifOrientationToDegrees(ExifInterface.ORIENTATION_ROTATE_180))
        assertEquals(270, exifOrientationToDegrees(ExifInterface.ORIENTATION_ROTATE_270))
    }

    @Test
    fun computeInSampleSizeLimitsLargeImagesByPowersOfTwo() {
        assertEquals(1, computeInSampleSize(1080, 1920, 2048))
        assertEquals(2, computeInSampleSize(4032, 3024, 2048))
        assertEquals(4, computeInSampleSize(8000, 6000, 2048))
        assertEquals(1, computeInSampleSize(0, 0, 2048))
    }
}
