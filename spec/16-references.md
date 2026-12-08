# 16. References

Every scholarly entry below was checked against OpenAlex on 2026-12-08; the OpenAlex work id is given so anyone can re-check it. Where OpenAlex's year differs from the year in the key (online-first versus issue date, or an indexing error), both are noted. Entries marked **unverified** could not be checked in OpenAlex; they are cited from their publisher's page and should be re-checked before anything is published.

Keys are used in the spec as `[lit: key]`.

## Beat tracking, tempo, onsets

| Key | Reference | DOI | OpenAlex |
|---|---|---|---|
| ellis2007 | D. P. W. Ellis. Beat tracking by dynamic programming. *Journal of New Music Research*, 2007. | 10.1080/09298210701653344 | W2052872069 |
| dixon2001 | S. Dixon. Automatic extraction of tempo and beat from expressive performances. *JNMR*, 2001. | 10.1076/jnmr.30.1.39.7119 | W1999949665 |
| gouyon2006 | F. Gouyon et al. An experimental comparison of audio tempo induction algorithms. *IEEE TASLP*, 2006. | 10.1109/tsa.2005.858509 | W2117330939 |
| grosche2011 | P. Grosche, M. Müller. Extracting predominant local pulse information from music recordings. *IEEE TASLP* (OpenAlex year 2010). | 10.1109/tasl.2010.2096216 | W2106375419 |
| bock2013superflux | S. Böck, G. Widmer. Maximum filter vibrato suppression for onset detection. DAFx, 2013. | none listed | W3113172960 |
| krebs2015 | F. Krebs, S. Böck, G. Widmer. An efficient state-space model for joint tempo and meter tracking. ISMIR, 2015. | 10.5281/zenodo.1414965 | W2404298818 |
| bock2016joint | S. Böck, F. Krebs, G. Widmer. Joint beat and downbeat tracking with recurrent neural networks. ISMIR, 2016. | 10.5281/zenodo.1415835 | W2572771584 |
| bock2016madmom | S. Böck et al. madmom: a new Python audio and music signal processing library. ACM Multimedia, 2016. | 10.1145/2964284.2973795 | W2405656250 |
| davies2019tcn | M. E. P. Davies, S. Böck. Temporal convolutional networks for musical audio beat tracking. EUSIPCO, 2019. | 10.23919/eusipco.2019.8902578 | W2984379537 |
| foscarin2024 | F. Foscarin, J. Schlüter, G. Widmer. Beat this! Accurate beat tracking without DBN postprocessing. ISMIR 2024 (OpenAlex holds the arXiv version). | 10.48550/arxiv.2407.21658 | W4401306772 |

## Evaluation

| Key | Reference | DOI | OpenAlex |
|---|---|---|---|
| davies2011 | M. E. P. Davies, N. Degara, M. D. Plumbley. Measuring the performance of beat tracking algorithms using a beat error histogram. *IEEE Signal Processing Letters*, 2011 (OpenAlex year 2010). | 10.1109/lsp.2010.2102018 | W2099221351 |
| davies2009tr | M. E. P. Davies, N. Degara, M. D. Plumbley. Evaluation methods for musical audio beat tracking algorithms. Queen Mary University of London, tech. report C4DM-TR-09-06, 2009. Defines the F-measure, CMLt and AMLt conventions used in 14. **Unverified** (not in OpenAlex). | none | none |
| holzapfel2012 | A. Holzapfel et al. Selective sampling for beat tracking evaluation. *IEEE TASLP*, 2012. | 10.1109/tasl.2012.2205244 | W2016885049 |
| raffel2014 | C. Raffel et al. mir_eval: a transparent implementation of common MIR metrics. ISMIR, 2014. | 10.5281/zenodo.1416527 | W2407685581 |

## Structure

| Key | Reference | DOI | OpenAlex |
|---|---|---|---|
| foote2000 | J. Foote. Automatic audio segmentation using a measure of audio novelty. IEEE ICME, 2000 (OpenAlex year 2002). | 10.1109/icme.2000.869637 | W2168249484 |
| goto2006 | M. Goto. A chorus section detection method for musical audio signals and its application to a music listening station. *IEEE TASLP*, 2006. | 10.1109/tsa.2005.863204 | W2123991323 |
| paulus2010 | J. Paulus, M. Müller, A. Klapuri. State of the art report: audio-based music structure analysis. ISMIR, 2010. | 10.5281/zenodo.1417288 | W2399467590 |
| kaiser2013 | F. Kaiser, G. Peeters. Multiple hypotheses at multiple scales for audio novelty computation within music. ICASSP, 2013. | 10.1109/icassp.2013.6637643 | W2081401143 |
| mcfee2014 | B. McFee, D. P. W. Ellis. Analyzing song structure with spectral clustering. ISMIR, 2014. | 10.5281/zenodo.1415777 | W2406676415 |
| serra2014 | J. Serrà, M. Müller, P. Grosche, J. L. Arcos. Unsupervised music structure annotation by time series structure features and segment similarity. *IEEE Trans. Multimedia*, 2014. | 10.1109/tmm.2014.2310701 | W2018830110 |
| muller2015 | M. Müller. *Fundamentals of Music Processing*. Springer, 2015. | 10.1007/978-3-319-21945-5 | W2478051194 |
| nieto2020 | O. Nieto et al. Audio-based music structure analysis: current trends, open challenges, and applications. *TISMIR*, 2020. | 10.5334/tismir.54 | W3098447809 |

## Datasets

| Key | Reference | DOI | OpenAlex |
|---|---|---|---|
| smith2011salami | J. B. L. Smith, J. A. Burgoyne, I. Fujinaga, D. De Roure, J. S. Downie. Design and creation of a large-scale database of structural annotations. ISMIR, 2011. | 10.5281/zenodo.1416883 | W2293125622 |
| nieto2019harmonix | O. Nieto et al. The Harmonix Set: beats, downbeats, and functional segment annotations of western popular music. ISMIR, 2019. | 10.5281/zenodo.3527869 | W2990861008 |
| defferrard2017 | M. Defferrard, K. Benzi, P. Vandergheynst, X. Bresson. FMA: a dataset for music analysis. ISMIR, 2017 (also arXiv 1612.01840, W2580221632). | 10.5281/zenodo.1414727 | W2963358591 |

## Fingerprinting and version identification

| Key | Reference | DOI | OpenAlex |
|---|---|---|---|
| haitsma2002 | J. Haitsma, T. Kalker. A highly robust audio fingerprinting system. ISMIR, 2002. | 10.5281/zenodo.1417972 | W83334756 |
| wang2003 | A. L.-C. Wang. An industrial-strength audio search algorithm. ISMIR, 2003. | 10.5281/zenodo.1416339 | W122994913 |
| ke2005 | Y. Ke, D. Hoiem, R. Sukthankar. Computer vision for music identification. CVPR, 2005. | 10.1109/cvpr.2005.105 | W2104160358 |
| cano2005 | P. Cano, E. Batlle, T. Kalker, J. Haitsma. A review of audio fingerprinting. *J. VLSI Signal Processing*, 2005. | 10.1007/s11265-005-4151-3 | W2047411082 |
| six2014 | J. Six, O. Cornelis, M. Leman. TarsosDSP, a real-time audio processing framework in Java. AES conference, 2014. | none listed | W1482902923 |
| serra2008 | J. Serrà, E. Gómez, P. Herrera, X. Serra. Chroma binary similarity and local alignment applied to cover song identification. *IEEE TASLP*, 2008. | 10.1109/tasl.2008.924595 | W2137319814 |
| yesiler2020 | F. Yesiler, J. Serrà, E. Gómez. Accurate and scalable version identification using musically-motivated embeddings. ICASSP, 2020. | 10.1109/icassp40776.2020.9053793 | W2981672232 |

## Alignment and sequence algorithms

| Key | Reference | DOI | OpenAlex |
|---|---|---|---|
| needleman1970 | S. B. Needleman, C. D. Wunsch. A general method applicable to the search for similarities in the amino acid sequence of two proteins. *J. Mol. Biol.*, 1970. | 10.1016/0022-2836(70)90057-4 | W2074231493 |
| sakoe1978 | H. Sakoe, S. Chiba. Dynamic programming algorithm optimization for spoken word recognition. *IEEE TASSP*, 1978. | 10.1109/tassp.1978.1163055 | W2128160875 |
| smithwaterman1981 | T. F. Smith, M. S. Waterman. Identification of common molecular subsequences. *J. Mol. Biol.*, 1981. | 10.1016/0022-2836(81)90087-5 | W2087064593 |
| gotoh1982 | O. Gotoh. An improved algorithm for matching biological sequences. *J. Mol. Biol.*, 1982. | 10.1016/0022-2836(82)90398-9 | W2068448872 |
| dixon2005match | S. Dixon, G. Widmer. MATCH: a music alignment tool chest. ISMIR, 2005. | 10.5281/zenodo.1416951 | W2142927150 |
| muller2006 | M. Müller, H. Mattes, F. Kurth. An efficient multiscale approach to audio synchronization. ISMIR, 2006. | 10.5281/zenodo.1417408 | W67806156 |
| salvador2007 | S. Salvador, P. Chan. Toward accurate dynamic time warping in linear time and space. *Intelligent Data Analysis*, 2007. | 10.3233/ida-2007-11508 | W2144994235 |
| ewert2009 | S. Ewert, M. Müller, P. Grosche. High resolution audio synchronization using chroma onset features. ICASSP, 2009. | 10.1109/icassp.2009.4959972 | W2100816929 |

## Level generation

| Key | Reference | DOI | OpenAlex |
|---|---|---|---|
| hart1968 | P. Hart, N. Nilsson, B. Raphael. A formal basis for the heuristic determination of minimum cost paths. *IEEE Trans. SSC*, 1968. | 10.1109/tssc.1968.300136 | W1969483458 |
| compton2006 | K. Compton, M. Mateas. Procedural level design for platform games. AIIDE, 2006. | 10.1609/aiide.v2i1.18755 | W2137369968 |
| smith2009rhythm | G. Smith, M. Treanor, J. Whitehead, M. Mateas. Rhythm-based level generation for 2D platformers. FDG, 2009. | 10.1145/1536513.1536548 | W2138852375 |
| smith2010launchpad | G. Smith, J. Whitehead, M. Mateas, M. Treanor, J. March, M. Cha. Launchpad: a rhythm-based level generator for 2-D platformers. *IEEE TCIAIG*, issue 2011 (online 2010). | 10.1109/tciaig.2010.2095855 | W2152468133 |
| sorenson2010 | N. Sorenson, P. Pasquier. Towards a generic framework for automated video game level creation. EvoApplications, 2010. | 10.1007/978-3-642-12239-2_14 | W1605527696 |
| smith2011tanagra | G. Smith, J. Whitehead, M. Mateas. Tanagra: reactive planning and constraint solving for mixed-initiative level design. *IEEE TCIAIG*, 2011. | 10.1109/tciaig.2011.2159716 | W2108806781 |
| smith2011asp | A. M. Smith, M. Mateas. Answer set programming for procedural content generation: a design space approach. *IEEE TCIAIG*, 2011. | 10.1109/tciaig.2011.2158545 | W2152660354 |
| togelius2011 | J. Togelius, G. Yannakakis, K. Stanley, C. Browne. Search-based procedural content generation: a taxonomy and survey. *IEEE TCIAIG*, 2011. | 10.1109/tciaig.2011.2148116 | W2168115594 |
| snodgrass2014 | S. Snodgrass, S. Ontañón. Experiments in map generation using Markov chains. FDG, 2014. | none listed | W2577482072 |
| karth2017 | I. Karth, A. M. Smith. WaveFunctionCollapse is constraint solving in the wild. FDG, 2017. | 10.1145/3102071.3110566 | W2752727877 |
| summerville2018 | A. Summerville et al. Procedural content generation via machine learning (PCGML). *IEEE Trans. Games*, 2018. | 10.1109/tg.2018.2846639 | W2586544230 |

## Standards and non-scholarly sources

| Key | Source | Status |
|---|---|---|
| rfc8785 | A. Rundgren, B. Jordan, S. Erdtman. RFC 8785: JSON Canonicalization Scheme (JCS). IETF, 2020. https://www.rfc-editor.org/rfc/rfc8785 | standard; not an OpenAlex work |
| oneill2014 | M. E. O'Neill. PCG: a family of simple fast space-efficient statistically good algorithms for random number generation. Harvey Mudd College tech. report HMC-CS-2014-0905, 2014; https://www.pcg-random.org | **unverified** in OpenAlex; our implementation matches the official demo output for seed (42, 54) (`vectors/detcore.json`) |

## Software

Licenses as found during research. Re-check each before a release, since projects change licenses.

| Software | Use | License noted |
|---|---|---|
| Symphonia (Rust) | audio decoding (05 sec 2.1) | MPL-2.0 |
| Beat This (code and the small model's weights) | optional neural tier (05 sec 7) | MIT |
| madmom | reference reading only; models not used | code BSD-style; trained models CC BY-NC-SA, which is why they are excluded |
| `libm` (Rust crate) | deterministic float functions in `dmath` (04) | MIT or Apache-2.0 (re-check) |
| mir_eval (Python) | developer-only evaluation (14 sec 3) | MIT (re-check) |
| FFmpeg, LAME | developer-only corpus encodes (14 sec 2.5) | LGPL/GPL; never shipped |

Chromaprint was considered and not adopted; its license could not be confirmed during research (17).
