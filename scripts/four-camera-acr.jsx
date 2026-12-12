// Run a copy of this script in Photoshop (File > Scripts > Browse).
// Use an isolated folder containing only RAW copies in raw/ and an empty tiff/.
// Preserve the local Camera Raw defaults and the native output depth.
(function (root) {
    var raw = Folder(root + '/raw');
    var out = Folder(root + '/tiff');
    if (!raw.exists || !out.exists) throw Error('Missing raw/ or tiff/');
    var files = raw.getFiles(function (f) { return f instanceof File && /^(Nikon|Sony)_.*\.(NEF|ARW)$/i.test(f.name); });
    var previous = app.displayDialogs;
    function log(line) {
        var file = File(root + '/acr.tsv');
        file.encoding = 'UTF-8';
        if (!file.open('a')) throw Error('Cannot open log');
        file.writeln(line);
        file.close();
    }
    try {
        app.displayDialogs = DialogModes.NO;
        log('Photoshop\t' + app.version + '\t' + files.length);
        for (var i = 0; i < files.length; ++i) {
            var file = files[i];
            var dest = File(out + '/' + file.name.replace(/\.[^.]+$/, '.tif'));
            if (dest.exists) continue;
            var count = app.documents.length;
            var doc = null;
            try {
                var opened = app.open(file);
                if (app.documents.length !== count + 1) throw Error('Expected one new document');
                doc = opened;
                var sourceProfile = doc.colorProfileName;
                var srgb = 'sRGB IEC61966-2.1';
                if (sourceProfile !== srgb) doc.convertProfile(srgb, Intent.RELATIVECOLORIMETRIC, true, false);
                var opts = new TiffSaveOptions();
                opts.imageCompression = TIFFEncoding.NONE;
                opts.layers = false;
                opts.embedColorProfile = true;
                doc.saveAs(dest, opts, true, Extension.LOWERCASE);
                log([file.name, doc.width.as('px'), doc.height.as('px'), doc.bitsPerChannel,
                     sourceProfile, doc.colorProfileName].join('\t'));
            } catch (e) {
                log('ERROR\t' + file.name + '\t' + e);
                break;
            } finally {
                if (doc) doc.close(SaveOptions.DONOTSAVECHANGES);
            }
        }
        log('Finished');
    } finally {
        app.displayDialogs = previous;
    }
})(File($.fileName).parent.fsName);
