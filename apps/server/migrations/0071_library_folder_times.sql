-- When each library folder was made, where its file system says: another
-- drive mounted where one was has a first folder with the same device and
-- inode, made at another time. Recorded again at the next scan that finds
-- media in the folder. See `library::walk::FolderId`.
ALTER TABLE library_folders ADD COLUMN created INTEGER;
