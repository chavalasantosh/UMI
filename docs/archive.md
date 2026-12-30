# Saved conversations

![Read-only saved conversation](archive.png)

Choose **Saved chats** after exchanging synthetic messages. Select **Current conversation**, choose 1, 7, 30 or 90 days and enter a unique password of at least 12 characters twice. Use **Save encrypted copy**. The default is seven days. Save again if you want a later version. Each snapshot has its own password.

To verify persistence, press Enter in the lab terminal to stop it. Relaunch the lab under the same operating-system account. Open **Saved chats**, select the dated entry, enter the password and choose **Open copy**. Use the Orbit or Harbor view and search message text. Closing the dialog or selecting **Lock** clears the displayed copy. The viewer also locks on a two-minute browser timer. Do not rely on a background browser timer to protect an unattended device.

Choose **Change password** with the old password and confirm a different new one. There is no password recovery. **Delete copy** requires the current password and confirmation. Deletion affects only that copy. It does not recall messages, erase live data, remove backups or guarantee forensic erasure.

## What persists

- Each explicit save captures up to the last 500 entries per side and their last known statuses in one read-only snapshot. The archive is limited to 100 copies. Opening an archive never submits an event, retries a ticket or grants consent.
- Expiry uses the local clock. The lab deletes expired rows on startup and during archive requests. No background deletion occurs while the program is closed.
- Windows uses `%LOCALAPPDATA%\.umi-lab\archive-v1.sqlite`. Linux and macOS use `$HOME/.umi-lab/archive-v1.sqlite`. An absolute directory in UMI_ARCHIVE_DIR overrides this location. Keep the directory private. Anyone with access to the operating-system account can copy or delete the database.
- The archive uses ring AES-256-GCM with a fresh 96-bit nonce and 128-bit salt on save or password change. PBKDF2-HMAC-SHA256 uses 600,000 iterations. The copy identifier and dates are authenticated with the ciphertext. Timestamps, row IDs and approximate sizes are visible. The password is passed to the local Rust process over loopback HTTP. The program does not save it in the database. Use a strong unique passphrase.
- The lab uses temporary plaintext messaging databases and plaintext local transport. This feature covers saved snapshots only. There is no end-to-end encryption, separate OS identity isolation or independent security audit. Use test messages only.
