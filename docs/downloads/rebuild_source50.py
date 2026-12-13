"""独立验证、解压并重建 .49 完整源码、四EXE及全部任务栏载荷。"""
import argparse
import base64
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
import shutil
import stat
import subprocess
import sys
import traceback
import zipfile

FILES = 1915
TREE = 'd68ac4ce0c91af32c8c371cd12b9203539505ed2b4594cc35bf95ae2993b45b0'
ZIP_SHA = '117a47f4187b638ad5ed40c8818d1224126c29da40043e1c7b97cee1fd186906'
ZIP_BYTES = 29777266
HELPERS = 'P)h>@6aWAK2mk;8ja@{l5rF0Z004IZ000R9003ieZf0p`E^v7@kjrYrFc3xe`U>GqEC|AqVmA(CQIbUqp$T>OK_+q}>KBsw`25<}sTK!mj_xo_<A;upI@;FN)OF+FBfU&d^0-?aW<?IC=c?MTUbL?Ve>CBfS0+Z+-@`@srsdyaMGoh;kN5NG`g*MPX|c_+HJvCx2`X?iQ@{#X0V`kytb~=Y5>~>>#pYlEK7rer3Mqw@no}iaC^18sEfocBz#J?XxtWFrtJ8TCY)9yHeq6Lz#Zu(MX!<nqb;76)G(>N7xAP```Tl=Pym76$-rU`Um@Yro$<$WnMZ&l>zYoR8A5cpJ1QY-O00;m80F7NsC_ORs4FCW#BLDyq0001QcWz~5Ut@1>baHQOb1rastr=T$(`NQPze1~hkyBMT=F$#>9s)7oZb&joC=YH%Bio-7HL~Q9WRkSonWS5WP?9E;0tG?~T__A&61rsrOSt@)TDJ4lzp&?g->0h`U}rZEu`cKKo%=ZwMbTe-=&xUDKD+Gy`h)P1UHW}-$$$FK_Vu04=Ht%mo9zb|{cl&=_m^557g~2#c5nUEeD<h)<E!TL`~Kx6;pCZ-A;Dj}w7a;}+FougZT-IZr6`JhMy+l;o>2A{>ckavS19*Y9lI7h;IHQlD+HJea6WZyE4a2@hE~_T8Pg~Qcw=xIfVc~8aOurBM6Vdubojuikv`7YwyMT-K;YQ$;KYP192*^(93LIl3PW(?&ggx8Kutkrieb6L@uVy~_Z$fsN}5(ROrmKS#UZY3o+VNSU>#z4!ahNC8+9ZtW-^SSrF+I%5-^m;8y24OsO}QDl!c+uV}Fr_!ie_K=uugyJ9e44u2vzQZkR4Gl?98CiYzoN&oJdap~qi-<n$@+*vZ21kSv_YPikX><N1+Ec3l|C^!4GzWZ_hPLQn-)DH&Epauwhzo*>>B<2VT#az$B~Q;v>~4&(31!I7cid{2)3Qn9RzjTS~G^W)N-a=b8{NAj5|p<g%v=Z43p3L}G)c|25_=Ol4z1}KGqkByc-C1tM{Tevz6^fP^D1`BwK;e4FVX`pjPH@xGvQ?Tj{uTU`wr80D8bbKgDhCTu%^i@bT)UQziYZ=~xG^1O9n>kF6i3SIi8=nziR#wX3MIO-_mQl7VL@PC_RpLnda~~Y~FcVVd_Y@y31=5X;j~>fUOlXBugD3KwgDijtG5TetwBV4cgnTkUNMzB~`u?{6x3$jJj=y%*zx!+F$vu%#Mdx)vpkkzHDI-*EN6-Yr5**!{Cene-R3t)Z?~r-F6mazzs)wkQa!dq&`KG_~ymf7R_u7*lf;hx$IF?W`%ARD@^l74oAwfgstZp_)EGRPF&O=pd*cOc-WUoq8h+=k1smz@;re}sg<>-vUkt4$XTt@h-5Ca&t=YscW(Xy$#t^i>q@o?gHL`!R$VHuvLNiH#~G6?N}r`gT|jWOgd!+FZYsC%+7qdOJNC6F2_u9`cL<z(;=q8V(SQ9^QWAe0HQX6zce5VBS{6s87zEGB@I+AI*1$h_ftnmwydI-tRbIpP!RtkS4g;MmgXiTpS?7kU9zJyHPcog6*Ybw4y-_&Bdp78M8bPw&iue+WG`IC(OnP|O{kN(m9y5F9Li+ZR(g1Ql_(&U-2`07#KX6FWdROxy~Z*pa$;%Umb(budFOB1%OkHQNGOsLEaduBSsjPvLS428yOE5!`Ngp=0zACIRO;#`H9CNJTxao9-Jlj(^jpUD8c(D#%`1!wrxkv3Rf{(@4YY++FI8ouDZ8mPwrIsgmAUpV}qO3(_=0E!nmyCGt8mPKCI$3c$<4Kn_!XD5_i6=PVw4WFCS<cc$H#(3pv7O(l8_T`KSqh8JOU$!j|mw}{wE-Kb0z2c`m}b>(&nG{XyArc1R62_nJgpsoN7lW^gIOHAw_p)x^&7!Sn)i6Vi~(FnqzUKQ|4+q0pT#C(qyb;;CgrHX!72uod5GctmzV&xD|oG$o}Z?rZZ`kO1Q<#m7gmVf`Ezj76--u`U-XedZgWPXLG(CB%%$5K-|b_0rNS|;KBKww!o6tiQ+F3(10Oc@aL3PCVuRbmFD2nd?AT%=Zxi012QlaOd61QY-l>J66z-^oJForWS@S3x@_{EtcYXQ8vU;jdl^mE^Clv>x5Vigxn{e|^jU`oTW`?$yryFWX;lw-%TFcyY7&`c`XYY2aY{{<qNIwy&(T*6y?}T=f6F4c)K*@`}It!|wHSoyBWV9HFxfSs7K7L--RIX?|efgTslK4?>tLCOAYwd=x&VDSOU>8jeuW3tC#`m`g!-qG1D}K`N8?b})OEwoNXvD&2f#AqQc5Fq_RrO$n>vnLV-uKLYrXqSxz4lr{tWu}W!|8kK3{X*E~nq?sBZ!_gdK&!*Y}V(N9se_@(^7x#<_NE;q|7JHba(U~3Fk1qJH&ULoWf#Jk1ccWV5YNRI*dKmf>`Ck=^zdNHr`i0t$JzkI*FeunF^h2IM)qz~LcglEszIgX+;nI-mkt$d(*E#>N{nhsF;-Y{4IX`|VU_=rdTVNUVvMIH?P-qPgVL~>6pWwq-=g9c9Z!h&|8+l#|(lpeRh6AM!Nz;A@bqKiuDXK6BQqtTGJ!>e1j%T&ExC}bX9)y_bm?)xUTb~if7BQ%USAyXRBeq4rOI;E^-CL}h?v-c28DfW^$zgArF+i|i0F!ob&|guEa}cMxb>Dop+WzHdG1KL@JgdgtHgwg4=|&>$>l8d2^PP}-S+9dBNxI0xwDB%s(bWJT^EX%jF41@w5V7mw;xLXhOpL2y6lypDG0r#!aT$sOho_PWoV`%0X2YF{#RjFS&jCp~`*0{ruhHR0uV|$OkGLrWYDSY-5@2S8Bf>y7cL2s^`~geue!tz?{8#7IWfrZS*XNthzTUmQE~dEBvjn*pC_(>4!&7W{)%QPq-!-O1l%a0wWqA0B^N9sfFT#Ilte_XHOKHb~Xc3}D4)!n=d(M^48m>`--odua1vZla75~!9=FZ*rmFvxC7yY%Z&i$qK!)yN9-@DT)6Ep3GJ=<2wmelIr0(PC!UeeicV2w+Mq6CX6CP8y&)qnK8zwtm!;p?U;Irf|a1xXU)iAT%`kkEwaWg@m9S0|pMiba-RGnww#r=vK<q23fr@GP)hsVh^mt^xuU+qo-G#FV3h6y;eBb>rFfJ(cp-mLHflUv4y?-C!=&zVl00Axsj&#-AD^8W-Zz-F$4I?kA38J85&W5v#0QWnxO*!%Q>>GE$rfU(V<iyY6Wa_l+8K@UG<GevEZ3kP*raPcLB!VyiYS5%<9Y$Do}k=7d-SMYV>nAQMN()B*4p^@)3wh836%^+wm4{-bqXO`rdxx$|=O{HlL<m1~bxM9OY-EI*?0t&aqaV0M5uK5PsW!akSE5fsuiht`G5{)@%rzJ*HU+6@P?Hz?IKOFA~=@X#bWlIGhh3SA?$5*?!1E=`K@WZT7%HPVgdwxFUj{0s{WcBAmNlgo<J$IEYFJ<OKGu)pJi1``)B-)q6f_iLzpmfB;meA$@*Wj13=Rkh1(H17s1VA{cDlsE-B4stLqTcpTeV)2TYn1N|!L8^EYdXVs*Fc1+(7}z=WCP~341eA<;*^V^^fqm)V&|co&z5J@Re3j+U&YhL8R!37CXoPmta7dLpcXVhqt~oU-b~ePiVX2~C_8O4cOub=2>TopM(IA8xVy{L8W1N|ncVA_@R)Yg+reP87EOCsg0d<?bOEhbHt~IFsHQ1Zy4jxkBC$1~V6#apv;%*%^z;vG!pQ__fEH80Si4PtOG@=-<5JilAqzmLDfYewO)+)-9WguAgqiR{^i3b1wHPqS6>0f`)zIW9>x4dV-d(J|XPkYDn|1YLfLSZf1co4<(e;Kdo{qS3y_^ir1#s0k#1|tid1Ejr}R>I^Lau13}xeQYPEKy7Fy#}_=vEmW#X=lMbRFM@pZrXSHCKN%su=zz_uNw2%`U>IqCC?=BPXKf?tzk>ZJWf?9RcZ$`l}F~i;0;BVxRA6_c=EHq_LQ|Y?O%8HwQp`hvjF2snIzLj53gnohx+*!^sa0gpjCBF8P6Y^loB5)@EgIg;R1XpVvB)ru%jrMNDhDVr`GaQf8}|P(GEKwW;n<h4pz~a)*_>oXAHBVa-R5|im{9^Q@%~%sji~WS?nRGi=v9{7tj62m$;^GK52b(ul3FS=FavXFK&qM;U+sqJm#UH#u&Bue40{IN>%g?MG7^AIG`u4CdS@Bf4lke${s^--G=ejRpE;n{dU%$%LJE{mSU2sC(|qF`Z99j9VGf0{<36yo?VOYXp~cfV;Tj9oFr2PF<x>mf-2#V?5aif2EV7w%hB~ha6J%v4%Z7)No{10sEiOG9pP8GsUs?L8zv^TTm(1}0`89h*&$NJB%w-ZRiRN1z3<J2Wo}<gy`NHPF2Z0_!>D7Hmx+bti7%yGB|kEFbT~i6-=_8jd>jg3KQ2rZ062u@nq@z7fB)wq4S(@)A`dX=FPO}<?^Qn+s|`#e;^E-rS01-kH(R&v!S<#FUVZg(`@(W-<Ci~PtaP@XHebGOfA^q$^O^trJNBH_5FGKKh&heA2bAEkzwtOhZ}mt2)|&VQooFxz$|Cp5<VGn}QCFl6z&9}nJ)r#%<}OG^VoX1YoYn(1hp6<xVXQ3u1by_r-S4h<wzk*~7JJL($DLQNL>X2ReaT@bv`#nm>;Ycg-U@gSW3_edwtxN+=!ECC^)1k7XY+1nYpHd46^5lApE_xNR+Cv<jtt8(y9_nNb8Psc1D;^Q*E}hf31jZWGjcH=FLEL#rUFu~%Dh^JEtc1C)wh@@;=!EjEhdqJQbv!b(dv@y{(`ZrY}zh#cMGmZYEfB@CN8ySca>`LAPW>lMhUic9(3!f$Vh7RsTg7<*5tTV&%yuW*+bcgaB8iEeMYcj%5^(WVM04o7#SKp!%Zi)f7@yA{OF(iZTH$EfBl=@JA`yksnlT-r!wL0F4OlPP)h>@6aWAK2mk;8ja_ITAPNN*000F>000pH0047!aBy#ObT4jUbZK^FE^v9(JZp2?Mv~w8D{x5d6%f-1DQ_O94X;j?Xq$;5DipQ8D=rHKf+G<Y2yg*Vls1+Be*Ksk%mAS5+}?dSl}jQqGd<ls{ho$h*PR|Rv35Ruyt;7mohYIz$+Pk=&b}0-lV|C(Q*DIvD6(~4z`U}GvUOCfU#H2ch>B<D*E6Tw?{;}n1+MG%?uvZtgyG%3+7}`Won(tcPLySN#h`mV`7F+}N<38nNI$8bcd%<zIxz#159IJ6$@GMSTJx#QGxa$ydD$+iHUL(wyN0i7O8H!>k5#f2y&gOWaDI?vr6?+I&<7d|57&4=N0I^+eo%-qPalQn!`wn-mGh0`O0r$w*T8`{tNaP^12Quq)_rH6RY~fMoDyLCeV-Hp;0K2&slvOw=v_?De}+N#LsYEt;zE=U!6aLY9k3gAxyWPuUcsrvRq`m@-sF6Gb<<dYzp8vU0e+Uj<IwHR&u)Hxdp2uKn@8otDk`oE@tBAMta=n_zT3h!wCMeK9-dvDk8kGF8KJvMvb9$Rw|&QbFRHUF7G;$eZr?csC@kjR+sW13CkWSPv+>ouWBoO;t+kq0O)ffCT%`BsRgq3EU{M^zAsl|aYJ7G3OL+caa@krr&i32$O_HuZ!n6EP(w1+h)6076GB|&W-!1{$vtRt)<SP7W`ql*WGXR>D*F_FQmy_(Ld}V_<ySlg>o1fy~dJ0S!&pe(5GBLd#Uxkya>)RGPrf|HIY`3rE$+<Sni;vUUg}EI)0Dy0Q8lMBRuHH>M*mVoiJ6(MeaW%<6vbLmbA3M=j-0V4BKREiBC+l!$AY;<U==i<)huQe-BD@&i{5+ptcc3)i6e3!`K&0P0zn!7Lgbb^B1OVfFU!dSHsL9$j)?QA}&o0Avv+=mO?lO;~^j#r@+jUxg@8-k!@)8!s0SL*(<)!DA8<D1OPGCORy)cc+DilSL7o&Nx7k=+-_WrN+CbS&3InTFS(D=(F6Z8D6xPScU+MK$){&+K=`7CSa_}Ltn#{irpjj55zs&$&We(%@Y@$A3C>)8~v@}}PYY7To}Rln{<@ob#6lvX17a(eat%TK&{=C{1uq=X&;roG-;+&SV2>`^GP$E3(Jv>@Rs1ykicM(JLZ{wZzqm2+Jrk5MJ000iYOI%MQ5(gch+x|KNJ?ov?+$AA?$7r6u8!r6-AUPw^+HmNFbKS{O`MS`Ee@8pkgM#&mrt)ln=#;V*&z}Hj+`!30%)H%DJIIDb*KI=IkU}%=TC{4Yj1d|W$EEe7a8GRqz6l_sHel#9G&~JC-5^hQ6JlM>n(Z3DqVds_e=)mbX0Q?c3Fn0pLep`AzNQIkZ@C>+aP!GqB(1`XmocV7L0WeGyo`3oxxZi16A;9fsc$}avl?eA)66b3XuJ(6#00Z$0KIKW~A$CYh6UP$V7_f)8*Qok9`)>nSjS^4>t&;~tkH`efk3pSE=ax~qsfr}K2ib=Y`xt`+DK6k@MY=9S0JZSkRAl$nhGhBn=EHP02X=YxHhN07`)%_vQzzX7i?P4d8%w=-8<k1?*?qy!i{eqNZD6>`POKUaTgp@~Ke47dUpprZBT<0M<R2oe_@VNQ#`C3Av^A?vm_=LRZ9v3Qg*MO(!U?m<a&#Z}x5E=(+e^={rJo^@$Qn*XKJGgweFh%~xIupB!8aejuAU2V=ix)&B;QqNCK$9N)iWRxJw{0ytx_QcT1qBB3P^AzfeE@nCQlM3aT__c|HPQ=U6hu9+OS0hsSyHENVNB^isw^}twf}YvowdyMrtf5gE-C0dJ-cZfw}imu>2D37;H?%XMvVha(h=5@C>~N&8>Mz(|v;&oQdZ#aDHT1%qIAD^6hs(<Bp{`#C=0)H(nrb0q_>dl5{&k#V(@kUU&v%kg-m3Yp;q93LGJ#W;jp90EN(6RKV@BA)TmfK)I!R2DO%F(+4@I`9lDFQv~IMs~lMF{QC$d8v@8W6e^tlj;=Ah1H6P{l2jGx$s{h_XnZ%|Z7hUX=xYizVwPR=ogYWEl{&qVGkh}~d=DDs#vCn#C<qcm(suhWK|xH7E(xqs=o<28d5J`j5`!h})ZZ2lJMgnO$P|riLmpthrO?A|nAufSurfsJHQ2;b+K?J)0v529cmCv@I3vJ@6oA(P<K!HM?SLE){GR1)t?^fm1rm>e0KGC8V3WuT8|;_rgBnZ{C(}JxObQ<d2YDh<W#QMixBuoFu=qM!s(qpd5{fCM4v}VJ3sH;_)>M#X0elDZ$&$!~C2R0lb+iK~8I|HS=BrtmU|yKY&<0q&PpcQBhFp7Z<=q=@EV-iyMgs_lkL4kOeAsh8oXy@&XW*>d+3n3dyqvy=^!ImTb6B<p!G%Cvk{WiAZ!wz}YJW}j2pKa17(0lRj6=4Dp?HEUI`m4Bf}DRH`i9MhM{Kr3hF+q3U-k?lY09U3b!ySyUKm6>%*KKCPm~3&@;vo0nNJ0rf~UYhkmR=^!2oQG#zc?dVW6F&Xba~^qa{iklY~udu#q<Ov=we}8Nst=^__1AgMr_k`vP4%oj5dTvmmz!B>!g4Xi{oX!3o^yA4066HOKH`h%cbU6Pj4PwBcH(s&Ys6{Io=l(SAx)XZy^Q$0Rf4aSf%O7z!rOeMd@tA0#~%$*yV&sxehb1ka~$auIq{tV!v~V3X*9(kTu82=HM00G~ZJXeA}KeTdo<NOkjv5ye-&y%aPT1A9Y%P4pU*u|l>lKn~FE>&jj*1|7YrAU*RM^Gm3P2}rVF`k)CZ&Wkm|`R#Xm1nQGnc;LED$M8yka-l<oa1e&g*s^mX{<<$PIi%$J-E=m7KbziOVXSPL87#obb8Q_RNChsoI1um($pz0cXoj?sBh*j=MAZ40QJWNs{>TXG7&j?-$ZZ`0Nq{oKa{9>45rr^=l3x*0DG^3dvGiv?|D*K*tyN^GMvG-1GSsq+?&TLiHiivi(9dkYJ0?sE={~~qv+McoY#h#^+NkPB?o#nlbE6s5;%I#^@kYcCiX+X#A>Nt-fB{AqXYJe}-e8!F!GPX|suohG#gm{wplrDs3zwR5SfKP4KGtPq3?kx67MHr!;uVCBy_)snE_u=nQYsBqXl=e<|7mctb|IFsz!=agu!dXmgD*-e>X-*n!dg6L`!od>6)V^GJ4NF~K#X&MfkRkAkd!=mE(8<nd|w4=e((CE&Yt`9zY89Mq&E0v&lF-y(D;1y$@aCh_7%%U@~>~mBf?n25qgl)kCIG!Vfez4VmV5|u6iUYeTZF?`y?B=YtUk<Q)CgybCgm5)2S@d1TGX*)QzU2hdJHazi_ptx=ZEUtl3hZaGIvFmUuE2QsOs<Y~56=GML<iA17BA(~lmFgN(3&VbdJmgTFN_Q<3Lrj?D`OS_g%OhB2g>DlVeak;dM`JtTCHpAy30khfGWyM_epB6ALZ89jRs99COMHrKFK0tpc?L<je9hN933P+gtqJ7I0~<w?OI=~*gO;?ld<z<{qCbf#7l3(;borE!|)8<`IMZYW9@;z=fXg8^&3cP069FDk_vnNHj2S(OpH#_s_Pzc!`XP}dCPkWJguZBjyUI^Hz>)G>Rh1T$IJ;wT-BA&}sF%6lkD>_(8}rtrIIj#+~3!(Z*!Ksj(=h!HXdrT_#b!5cgc0nXs*-M79YKo^}8m|&k}-$-dykq%`NuMmT64qVSOUE#o=oT36S!<pi=L>Up56*k1Db>2rbT6x=Ap~?El$0GvH5JNCn3O2J7ygP-n`GfzmgKzzaG}@IQNF@k)wk}5$D|t<#o!87AC_4Df@Fss~8V8ATh){AXf~kwwVJTT`2)?iChDt7Wd0G9lLLu$h_4H=mKBksk!yW6Ih(?6mQKz|-)c~n3N|1S@!PB^b#{jDqb^YRp;lG_|3~-N-#~Kxjj-pYc3@kyuQpHovktRYHcD2Z^-L%fhDCH_nFrOqZ;uH)kx<{_1$@3nam<NN4?(j~_ZzR81ny}ooas&!0lr!L>25P(^_9!$WDa}$OhhR}*ZV2q$LdKWCol{752`f3~5tptFM3sXO#A2{StHG#|ov`vsIhC&aJ){XX6Hhw`)Bw7z0SSnAc7KYuFGP-HjUiHNyiL<Fr@<U{+1mRU!OOyZ{hBub>0BBf>%i#^PM7C{O$U8P#TI?%&A>mNXDtu_#vf|_=e5cTFL0<PEL!I~TWbk<Rlh}S?$YSqr1<mh9FnFQ0N2dmZ)U_2wWHrfnMkFZ)O{8Z_d~-#%gxiibPb`ZtLQ3*;2rdR1V(%|Li$#McT$d-SZdW%J0e`TwNCLWv#xdY9rJF2Zw9w3QT&s^1p|@M1%K%dFPI2X#?elTu^m=m@62a!qTZZ*|J@J9T@-(BnPKK~IQix5{n)$};5{1mPYStYi|(X->!Sg4l>}RSq$4RIWWfps<z$vj;0Q$JBHmXBDa2J4tte$2;Y*F^xB_ViDEAAEMwXB(>EK5lVUjjqltbY16FMv+2A_dBYEVMsG&Ee|0#u~#^R(*V9h*1u8^XB8eq^#?w7_kab&><;pMsOm_HK7h*TG>~i{gVUHxb-;jUaZS4}3;lkU$JW7G1gCq6!kN1a5ZMa_q}9E>5<T@WJE%VUG2JA^ih36!$kG;cTy}i{K!-0~{KugZ_L+Rt%G`U!ZBKF^mxP_|5HGngVMuHA82I%gNOZY{A5JSQ)^xW|6`t%Cosg;tbpy<BZ|(`@X{<j0{lSpq2q*5uQUKZcZDu!z4NPM`w8QLkAii*J_-H9vasGbUO+j;Hhy#+K5KLs)+Oj>jq-lsQohu^YMSqC97zcK11Rti$40ujz2dG_7F{1qUOZS{A@n9;dCrw8%is|A3`=Ge-wX+GZ?&tH0g-JRD80s3|Zok=u9q5T+k2`DI@yb=|!49>!ieOWm>{G|Eu%HZ^xLt5h7&P{c=^5XFbrGZyZ~_u#Ub#d2H#wlcnE9!jeD>P!wS57CT{uhY&~;;KRZNaU#nq_gl8DHGw2^JtT9CK?uTF&;Z!%<-%3uyGx8m@mQ4QlKK<oMW`p$=*qL_fJnjX%h1TCjO+B6Ak{i|LOJdbgBP%LP&af9e(&<#euunDqwQ)Popwat?pNfs-Oq>LRzpG^P9b;>k9jw(x%jQac36y+Aegmg9AASdyVlx?4g(>!0ZYb10w;~x0WLZ24R8%;o8%sPitjhgt3+i-!rF!)zAQMez`(Wdyzut%GpY^xFnIc5aN4OzD?sw0HIk<!%by6FPaW9!M>hV{*mT)_NoR`_iqW43eKV&tlR8;Q_xx@OGSIXCBU}yZfxFOk_Cf060Zk+Fshz%QFU0+(T2v(=mKD{a&{4$b5ErQAFUSUbT1pe5sg}DfJLLAu1jND%jtSCDXa%KMR%2ipkr$40_@;H7%mZZ;(3r8NQ9agB-U1_F%nhPDtkG*ky3=WLD$?eS<X`1Qh*3l-FpD0cnS^_)z1oZ;x}zQjYE+d_H(p2|{5oWOi3heTUvY<C&7N{pe>8kUvoA{BW=r~y++?>xop)`~_)@0E*n^sO6rAu1q{t!RF!ShSU4BW$D~8@%67NGWgT_Cvm4sm=cz!v7rfgXk(k*MW(n!4c!I40sZbhjtX(`JFdAAMde_%VlRS`nh0s?}wq1NHI&Y*tLfG3d^M`YWFqPA4=4A1WpN|Y-7ynekvGJ#O)n=MGpE^e3QcNn~lPnx|U&6XQ;wVbEn5!Kw2hiE!|DDoAN>)Y`u7AO!RthVW+Ep+s5VoPf}be;vGiwAL+L^Py=M&+p}p(tXX8>@(z5bq^lh%9%|dQAQkI?AcHoH}FG7XSwRQ+HUmjstA9z<PlmDNsRaXq8u0zV%xn_t|wwvv06plo`PrT4@G3Pz;{PkMjfw2!bay8^1j3FGF(#zC3r>YAW0^Oe_-qs6L-8ae&o?@o!r#+4HH_4~_M2%=JvQ!E1F7W-4RL-l7sN@O>s0iKR;Gv7S64nV{-5iv$$oGBYp_##d)=FUJ>h_=|53WN4_M{B?3O0WcbhByYrjz7*)!U;pM(*NuBhEx8ficHtEjgZ;ggJ20I|1&Gvy%KOTC`N)FB!<`s0gGUSVIQ#bDEc@CtkC^p_(FTW-lp9qKl%|^^X;m2?eruRIqX6;ZRinC>I(id@>D8XHAZ`~^fH9+!JA)QtQPWDl;)P4?b@Zm1y#JvVjnCf!9fQIwAt01a5@Jn*DzU}hRCV{E?>3DZPDkX0897-ov)$b=VYm$EXb#l9*lVsQ+S}1Kl;$7vaIxyM(Nif;#t*X8*eE>NX%hDl>&Zum&a;1rBB%9M43O4IFx$GX(Mv@m_pl9V5Z@@EHaB?%)2^u>ixFDV23Bd|%APq4ujmY6Gqax(z9I$iG6twZ=Gv}`A9ngGg=2@?k*laHSlc3gNKS`V^7j{<jun^jY<b&Tx9Ow?0bJ~MPmhGm>avVN=9BNOkQvj8)8m`hOB=jy*oO9{0tSg)Z5M3&<-JlP2sh=}eW5N1WbLeO07J%-7aE_e?vaiQDVqK=o%#mq#5fFouc=+A<DKYAhxc3zPnQjD(?D>S?#oRhjwzyp>co<>(BNZ77PKp@o}um9J5qUomA>7`pC;&hv2Tnjjp8YWxveZqzMrLP!_fiCDP(`#eRcQxhu39-O-k4a*6s?V^KMmO+9el>4Mt7Y9b@}eov~@UqoX~If!OZgJszmBd&f{SWrz|N)h^SN$L6gDzI%tp6IvADT}Q({x_pJ9$Fx~>DT*Gn{W29^*hx07`q-w*_w1A^fSQZ=8M+jqI;>tj{9J3w(SCD!Kh)qIm=JnIG|(ryF)k^?L(S^24Ei<!lRSK3UUpEDf$b<V$*7iFn5f09t<LJDz0SH*ry;?YD`a%gHvLp9WBzy7axmmcvVFUh(kcVCTd*6B=MV75Do{hjC4;<{*Fq}<6@)+5_tI6dYWeXt+Gq%%QF}~(67*c~9~m&h{5J9F|2s;*pe^`|8i|nl5dZUr5&rTluJ}Pn(Kq}*3pG#qKRmEnK=@IpFW$Uk%~Eor?DRENibswtvzwTW`E;RjWKr|oL)AgNY&4*E_8)7QUpe^tK5qx_PdeM^S(Z@gRp#C18Qw*Lx0#KOb)$VDef|r+_nedlyeN~UE_ye-Pl_KocX*tR6fx(p5g1+NutkB}AqYuwaGXaHftuD()zr9!+v=lll3lMq)&rr<tTeDk5aA#`v|i+3t4VtD0PGn(7#(nrzWtuFmMROv^2l!LeC4jPIfDs~vS)am8Y4&5i^@HlU$URyYuIM?An?z0AZ_QN{ph1|fiLc&vkHrAy0G})P)h>@6aWAK2mk;8ja}ChR+TXa005#C000^Q0047!aBy#ObT4o*Uw3J4WN&w0b8T;HWiD`el~`?W+cpsX?q9*_OQg;foOA_>U<Q^t&KfjLyf~Rt1c4w+bj((!G?I#&4g2rA<BQ%br=4IJ;_-Mq-aYq1d7gJwP)^jENwO?imJ*(eO`K)VB<Cb1oNkBk_e90(I8p2=Rx~9G#@`%~l*+FvFG$Q&l4QB0gegh#Ehk&X(|j9xo;Mh<O_2*lV)0nSLQ*$Q)N?^4i6u!KNtVk(<O!A1Q54%$3(AtEgO$iPZmFfiUX`e=VJKp?&e+m%%wRYed?aI%grNE9#f9&ErGnG!&5<`GrKC|7OBGQeaxuOUB@G6*EpA{D`*{b01Za}XRV-9l_(?cdqD)jNXmC6r@I)&{vs6YP)Yk-j?yEO^d@otT2HWs-admwf3_FuqaZN#qCz@)ei`im+bKS#rYJBoC(+yJ@?PqzY-hS>X$ZPFd6RTVhP8e?-%{^Yaz4L~B<j?)&yE*%t?pd*a>TZ&kTus)1uRUwO$8g57>_jQSmZjRW$ypXZc2@^KVmEI)U+3F}4he1aUI!;j=isCLOf?FSDG8J4DQ9U^>@cq9Dm~{#skE#QCzq!e(_W^lQvCqe6w%(#WDZ^j!3-k!<p`+F1Hxw};QM96{LNa>INdj0u(UU3d{6bvJb;oZU6CcY!iW3-c`e@1ArVv!$ty@u(ki>+pynf0F(9I54D4JesKkr|Jh0LcVYx{|W0Encd@W8-0#hkC@WA$y_a?8LU!L7wPHsNWrv5g3e|2@C54gBIH9>iDeex+7Bye<v+h~QgtXp#uZ=$DcurDksor&D&Vm86(?j6?HanssTJ%c7E=%n+!Rq1vJnjoQ>b*j@CcMT{nH_Zi87(2yvOvs*PLo#{aGzB;VeBBiDJ5^@6L5RiCdBf|qNt1APb$)p>z4jd-v_u2gw#*6AF2UOi8(>gf+P={?bW_3LiAlE1S|&M{MzcT7RQq@!Cm2Y|(_X*MVd4{<BYvbeQ2X*yIp^YrQbG!hROM~d$-dvh`P}<L8?APGbJXOk-)jTuZS*byx;u+Yo~&D{er!R|+P#LLKIlFG?#JIQ9-D&pz_AzC?j*Jv2VFX9tk1TMnQ|xl2yR=z_$(K5#ve0!wfsU8)d7=*W>p30H>Q$2rA;Y-p(&6jKyK!?F1-67DQHGx*^;KC>jN}cT^QNmQdDdhZ)6EvbmNFGDPY_m*pvwE9a}y7^c$o@_!9|}bbOg}7@A%#(!nzJKEz^~3yk0JoTn68$CPq)nkQew*&%H7YKWbl9Q%RIr63J-gMUn$dG<to31v1>ws%4nOs>Gwkp0KWYYz%3wtOM}{o)7Vnts#V*mYtO)$sF81~;0T{}KGY9gfUnh-MqMg4R~)^~Y7E5HXz8bb7kTK>$EzX!Lk+5Y3F8DQv6Do2>-UQ(zR|n-ZwRb1haPvRpqHG{|AH)D-|@EMI{wT9Z}(20VDOYA)HNdYL(ORC0#6i<aeTMTK8C&LP&GBjC;$r~W;d8hskr^7atayIE_P0B?70)v6X1gtiIV+~1*`#hL7oM&Daww-4dE0MP1c5iXwv)rRYzC`@=)9olh=>xbN3t@v&7zIxYD0tsFD>n%@*B<e^u<;e!K-|mo2^|A{qMOhlO*^*4Y;N-)jcWrj?;BLnaQp2Y>D<Po98nYo#cDV4y<_e%wE0aT#QSQS_M=!SmW@_2Zw9w0K3!@g_me;Xd6-!}UU_R+tVOuCn8MSvz4aF;BxXA&_IoQh&AZ@&PTk&ky3~Dn1-9#%YwzJ|_EefZwBxnSMt}%sV65w%<-o9&VjctvOxnyWyfs8E%y^YK$E&Ne9dbbmKTA@C4Uc*%d)*5{7-bBpx9HK-g7m~76i<5B2fLlC;R9ishf=jyb5Z>bPTFxN(>btwWwR?LmGLWUqOc@;7PQY*J?#cs5)Ei>}cT8hBe0{|G(Zdk;Y$Q7R7p6@g()8iskQ|PVAVJlmH)aIc`wWfx(A^X_Boy+B%e?Lqx-pHDu0VJny?+HeSy_i8E$g@&LE3Z(x=PoU7+p?|K&!X9n7G(AMhbd>{KNIc?%#(vy;(qh8k5m?@!{ZLoo(84hY9RYym~v^s_f<{*T-}famU5EhT0JE6u;mAway1<or+Mg76O{&Hi%c=>|{PaCeynq@&7p>2jQ2TadTfni{OiK?*Y$oRBoUQ$b)|aTdb(dE#?aqCnc}HOewgVIfxI5t%{CrJu7vr<Dp?<ghCddqRGY8d>YnKVQW0}QSd43xaqQ%k#+#}KT?R!60TR<0l{t#?h~z{(#e&&i?od9cJva571e+VV#qfk3!m>+B#N*Xi6T6N7e$+x@hI}lS+G-apZ3BN>#P}$gaud;#%UTkKl&boGW3afS03YsIm2Z8&mz=<kXu5_hfT=fKTt~p1QY-O00;m80F7PuqDcru4gdhKC;$Kw0001Ub#QQRa&#|qVQyq%Z+I?nd8JxybKAHP{_bDF^1hG>&B|$#x%1VX$`a$~VoQo7$Gu529EyZ2#uTX|NWWYz|Gm!w;5(IETTLdW0PG7EyNhR+(slg<i-RO(fwoV>doN?h0poXBve$UN-zRCNvBxa+{0u8LX|mHoKZ*bLLVG{_S>ud>D!FH|7yHcq%#+yGb^S=JbKOmz<tcMrE!+u4UK}TxmxW2pkJON#J?$CSJg)i0(AMMIC|nm`cl_Q@v*KIACG)+P(V~L$9AAqiJYPd6pYc*i7VcQ_oabR6St!wJ{2`1>RUVX#6BnaF^5F7aa>t65#^~I7XU!qPT4r9F<$LSeT4SN*M+s+^pE6j{VsXB+*khRaNx-aImidv#IX&#dz>2&)_P18bBIbdH;|#2frMoaD+6OPp%%hdFT)AUs`EE6vyUz53cBbiXhl}&s!W|9gtLug1)|co<7tYEZy`5Z+v62)rt}RW!VA(jjon&mMTiS#D_GUV+{`$7>V&mqKGaa5^It{`JzY)84Vs9O>Kv190W|sxEdGukjoPes2=tIauQ1uW^mhR1DI-cG1k@c_d>}kSB+c4^?R8f&B7S3qZvV@efV1Cv^>)Z3$WV&(|#)D0?rerg^oH)}qqfr#HIQ#RAu7-103@+=8uDrd}XrAB{xLzJe-$_+G#gj>M*YqH?ob(*}C`+TsxXV>iOr3wN+|}^BMK?vbgLdVu5BN;=mv$|AT{+Y17N08wfTX6$rs(DMc@M=hU-uBnhtg5$t2>%qcTR*zN#jwH$60I7M5IVNb}HzEp`=9*%3Z-^J><(Q4ddIJ9-(!Pm-CzDYSCCDk58~(u7)e8mp2kZpJvs7<T9Tv8@kOC4hEcix9p}jPzv&!`EW73k{Z&Jd9-xOq*CX&WZ7zq<Q9zO1<~X>oQ^LYsNp#88fq|h*P}+=ov)S`W}jls{S8;E;pnY9na-~p`y6JO=WnHAlX#yu19E&bTZ|hImD9d+e(g2;JNC3ryfmmxU+C<+_emJIdugIx`sJUae=}P+7Yn#?+a2HFD!xtO!$B=0%E%dAFBZr|?&|Hr8J2YKR6@$r6d6g`L8eBrXY*(_cc$)qF&jC{Wu0oaXYpL#lzMf99b?rvDJJgZYIxz)S-sC$`t&A`BE@gA!+B4=UEB3q5{|UKPd!vBFOe$13fTP0aetYe*A*CvOZS&#JzIZ9Qod<ys4~3t@)2>DXV_wc)0@PbB;5&=QnKsaL>b3T_R3W6ubsuOZT7-U|FwXwm3kyL-D|j9PA;Zx@k7qT+v3Pq$+x9fA-!;x*H?|>UND~TnDjNh;V=cw(UE{V8f09CyD;O1ZzE0SJ|RN$RBXxJge(fU3(g<QJsP?KZ!V#>Dy6=Di5y|*pOba}#3u4?dClvs8b_ci_aRB|kfaqI4}WKFCJ1-l<Kaob-teBe5pCfBb8oW=<1l;b5(7^sshlYZG0gof3-U<HYjXTl+Rb^)00~*}XYFU`YmbLMIF=MbSePiia$zd%nfBW3I#gx!9or>o&tAyxy>orMn0M!XkD*v}i0h}i{|tSfu5{SzyEY)t;C0u)ex-Ztk&oPsmq%H@lT_MgC{d!;kx4gb4VG}do@^`4-*{mJJq-jMODWi$G)+>aHi{(N4gkoakU8F@D5O#*$_vC4$|&psRg%~&>aHY?p0xFomTg0h`Y4TISy5;SW&zuv*dix%U4ye|W0g#vS(weB2|t@AabYz2ptxhHVcI33Br&T6U}P&|SXVt^dn7JpzvUq|cke|xE5s@8;YLH5r-`XbUh0LMl}0IqNp4i`xJZh|9%X3gQw3D+fQ~fDv$G%Vf#M$^=^%O-l%h#{mq1(+hrVHI&x`e9<pYWYrmfP39!OnL2HH}VQSCY0sQJ@|W26io7ptinr=17e#kaybN~hzFPPO&YW)<B(v_WaRa+#p#5o3D;?qv+@!HZW`CCn_0#<$*!SFa87pTaQVE#tH`RYBWoiRAqdW?NAwOA<T5?QiJmS~scWg{v`dS8W@op{=9Dzth543*qWU<n7jhcdAy}l=_X6!3zp8`h$>I>$=%AoYct9_W{{i@RQ0Yi>mo8dz4Q`vALZ@jK=l>bun51w}`O)8LSoIe<h?m$trOe1$Sv_s;ZkTh=HZOz`wy@KzU;Ql(LN>S((^_o;<`XDC&NthO3-PZzwOsD!Gz@EqvaTf7DJglv6?nrFF#OTO7n$Yl}BmE+8q@7njcTV)eGUk%9L2vw{*&F9$!phN{RAS(-#HiE!mCf*HcYKxw+pHyf5p6A6Ii=I}}MBV0LSD4x%?6G?DLDT|~VlE@^xc|m|Z^JG&DHcTVO8g>v#(TxEK>(=<Lf+s%?nx-fkDN04Ttf3yAqB=h*G>^S|<Q+=4`uEgCZ>FxFn1XsLy&D}}iuIK*NgqH^#epQZRgx@}0?A>OY7~V=X|h2Yb6I>Jrb)a5$Ttv3UQ{>~Jwrti+HwNH$&={5$ZP?0^)o;bMv453emNTrFNgE_c(@wsr;-7o!{&(gS4~e7Zzpg{A5hm(4P2mJY!ms(4(ShfqP}vj=Jgp=*?TeGGyL_aNIQkPPn3FUx=X8Yqn2aJrS|R)&&X_41MxFT`4;+?A<x|8PJC@x`3w1>NM%OJ!W6=3!aA%1GT{yyd{t*tI}=xAHv_%UG!4-~Ra*X_$uf@D*J^j{35~{-X+D~N$6<^_#Y2J^KWi}q2e`9$&omF0FoHZ#oPv<t74*^5F%bq@{UqtO^S6Kvc@z*NKr|J;qlIt>QE=FTRb3T01hhel7I5HHc|4f{!<PCAD<s@jWR($$6Kkz3Oi(O5?OcIq4g%az&)5*OI0zXqwFwn9G}ZAwTDne>h^Qr@ex?i50r?n{L;oH$#-2+RyS}Weq*)I!x7dYVNv}<Rtl8`nY$yX(xTKeP)To7U`!l+F#zrRte?9vm)_m1_EXINRSYXun7p5}_(tsDZwXUAtY)Qha+G{TR`Knt}0?*k)tdWyFX$qrjYX+U53BYF_a|<f@Q63ON@u|%Uj2bh5Ktd3>1vTnMbl@kHW~suTb(l#gl7dP!uf24gq$6)n0RH{(SjXn5A8*rtF9AjY1lsshzKXyFAvSE3{49+CZSg<u^1<WDKz`(47kJe<A`7Y49j+R2l}R_q%Pi1aKv<bdWYCYFnscaPFk1B`j7qZ_tV^HTpt7bFSkyG4vgnXDBIS$v4l=t{V&6hrl!msbkU=zfB=AEC1-iPk^Iy=Rb}uJa6LhpDmzVBL^bOGVo-LhTjaA>Iruk3R^%oVjr*9KBO3D$lwLvl5zdz;W#J>u@N1yF8?HqZ}5s%1bO@j(`;E0c+oT+<9^CZe@q~X4gwd(1aTk~Ml1jR<%2Pod%lx8r=q}&It4uE!;7w3D;+aM}5MwK5ga=WNzu?DEyLw-UlDAL56qXzgUhZDJ>;eAaFLV*r^d#hSHr=8SBm6g$0V`;B&`rVXT?545U>=!2+Kd0Z}Ay-u_#2y<#XjUhn8ZG5U+j%5J(+s}bYzK5hyzIKwob#k|PU2E`P4!*)2i%j~@;7SHb=^|ABoWwB*GhMZ>$q|rU)9=HkzU;}Py?vO@8x?jmn!<RH(tb<*;AV$!<2*n9GzEq2hxZ`rZA`5s<&ifq!Q+PnA&PV+S(Z#2DX5kSeQkFE4DGWltPG`o)pxjM_a+=Gctl{_I7t^tx;K~EvJj8#cq@k@mxu%*nCTvXhzh`PNLMCO9}N&v(J@9LFeI$S2bjBiXvoL9TohFp%U|eIz`AEgF1LX$26sG5l)7_w5}s@thmK0iXXHgGR6ZGmd8k_PTq#1l>eQjiM)!HGH5vsFP9DwwX;~@9r5ydM9q4;6C^cNU<%*9Z7OY&X$Q4zt?HJ742kz(e5e*l85(@=J;W+7*dx5gOK*{aYDh;!h3qMGdQ^12G$~%PQ;CD`23%LYcCWdvT4Vd`a=jhx#}#@gB3?~`Nr@y%CR?~m#037?GBj?*QGNVm)h~Ry4WzQ<x#U`;bJKqmA0n1NUJw>e_(o0`s)ItvJWhb|M821UBI8T`pPF%5R|#00I7)V|nxb0LkVBHAd?t=cp(e+|Ou@sO5*VCFTyVX_&kDw}mB0L13lg!>oyYHRW2sOQ_B%!^8!e)Be%s4>yUgS(Ijb==%d^gyXpV~3l~A<`DHM|w#fP(5^>Yt9LcRCG--%9~@sX-K_#BS<+0NUO)usEHpK94c_PEY^DmgR<Go$IK&%U&Ol5twO(O2^uV6XQ)x>*MY%fEH7mR6Or?WmT&C^4#CE7LWBvZ$JreDlEjH~ASn4t@kucsY1!Nh^skHAI_%1lY3JHmgis#a1yw2V))(Q>K?9i?<LjIpTCy{8r=-?Rq*H&BhK{eX^KMujn@!e`w3=CEjk1opBcmmRO?5;zFDDZAYG6y)CQ3h9(f|p4AW9in{SU3!~_m=X@`acv(}S2P=3}4M>SLPc^C&o>*pgSe0)Q+EDGp{C^N#qvPH&H-Q~bybu&le*lO}-;!?to48K<3uTNq>SJ}!GZilhyNvO=%!{If0V483CgSAxaBp;zviZNnjo{h2u1MADvZD8R9Pj4TeI;+7!|x&L2I@N%@e<!qbfQa+Qz|Z3$(D-yR&)7q*RgShtKXHiWwx4-4LPF3={6qgY-`=euAXrc6Xp<n^cr+W_bz)PcWPty^0iL+>VSf)gY-LigFG{(*G<%kFV~@Q_{u!`4^T@10u%!j000080001uT|}x8faU-I0CxcZ00{s900000000000HlEc0001EZ*FF3XD)DgP)h*<6ay3h000O80050$ODH`t^bG(2G9v&05dZ)H0000000000q=5|q003`yZe?U&V{dMBa&K&NE^v8JO928D0~7!N00;m80F7N}A0P?^761SRMgRa200000000000001_fiMpM0CRP4aBp&SFK%IUX?A5UaCuNm0Rj{Q6aWAK2mk;8ja}ChR+TXa005#C000^Q0000000000005+cWF-Iqb9HcVZ*p`ma4}zZX>Me1cVBaDZ);^PaCuNm0Rj{Q6aWAK2mk;8ja~PmNeDy^006Kk000sI0000000000005+c%`5-_b9HcVZ*p`mb75{|VsCgZaCuNm1qJ{B000F51pqw(002Qd00000'
VERSION = 'HarborDesk Dock 0.6.0-preview.50'
TARGET = 'x86_64-pc-windows-msvc'

def need(ok, reason):
    if not ok:raise ValueError(reason)

def sha(path):
    with Path(path).open('rb') as stream:return hashlib.file_digest(stream,'sha256').hexdigest()

def save(path,value):
    with Path(path).open('x',encoding='utf8',newline='\n') as stream:
        json.dump(value,stream,ensure_ascii=False,indent=2);stream.write('\n')

def inventory(root):
    result={}
    for p in root.rglob('*'):
        need(not p.is_symlink() and not getattr(p.lstat(),'st_file_attributes',0)&0x400,'source_link')
        if p.is_file():result[p.relative_to(root).as_posix()]=sha(p)
    return result

def tree(rows):
    return hashlib.sha256(json.dumps(sorted(rows.items()),ensure_ascii=False,separators=(',',':')).encode()).hexdigest()

def unpack(archive,out):
    need(not out.exists() and out.parent.is_dir(),'要求现有父目录下的全新输出目录')
    need(ZIP_SHA and ZIP_BYTES and archive.stat().st_size==ZIP_BYTES and sha(archive)==ZIP_SHA,'源码 ZIP 身份不符')
    with zipfile.ZipFile(archive) as z:
        entries=z.infolist()
        need(len(entries)==len({i.filename.casefold() for i in entries})==FILES,'源码成员数不符')
        for item in entries:
            path=PurePosixPath(item.filename)
            need(len(path.parts)>1 and path.parts[0]=='HarborDesk' and '..' not in path.parts
                 and path.as_posix()==item.filename and ':' not in item.filename and '\\' not in item.filename
                 and stat.S_ISREG(item.external_attr>>16),'源码成员路径不符')
        out.mkdir()
        for item in entries:
            path=out/item.filename;path.parent.mkdir(parents=True,exist_ok=True)
            with path.open('xb') as stream:stream.write(z.read(item))
    source=out/'HarborDesk';files=inventory(source)
    need(len(files)==FILES and tree(files)==TREE,'源码树不符')
    save(out/'source.json',dict(passed=True,files=FILES,tree_sha256=TREE,zip_sha256=ZIP_SHA,
        zip_bytes=ZIP_BYTES,source_only=True))
    print('源码逐文件回读通过：'+str(FILES)+' 文件；'+TREE,flush=True)
    return source

def build(source,out,cargo_home=None):
    need(os.name=='nt','重建要求 Windows x64 Rust MSVC 工具链')
    need(HELPERS,'独立 Job/桌面运行库缺失')
    helpers=out/'runner'
    with zipfile.ZipFile(io.BytesIO(base64.b85decode(HELPERS))) as z:z.extractall(helpers)
    sys.path.insert(0,str(helpers))
    from owned_controls import Run
    real=Path(subprocess.check_output(['rustup','which','rustc'],text=True,timeout=30).strip())
    linker=real.parent.parent/('lib/rustlib/'+TARGET+'/bin/rust-lld.exe')
    need(linker.is_file(),'缺少 Rust bundled Windows LLD')
    cargo=shutil.which('cargo');need(cargo,'缺少 Cargo')
    files=inventory(source);stages={}
    def run(label,exe,args,expected=0,seconds=1200,env=None):
        row={};stages[label]=row
        try:
            with Run(out/label,out/'profile',row,hard_seconds=seconds+15) as session:
                session.env.update(CARGO_TARGET_DIR=str(out/'target'),CARGO_NET_OFFLINE='true',
                    CARGO_BUILD_JOBS='2',RUST_TEST_THREADS='2',CARGO_TERM_COLOR='never',
                    CARGO_ENCODED_RUSTFLAGS='\x1f'.join(['-C','linker='+str(linker),'-C','linker-flavor=lld-link']))
                if env:session.env.update(env)
                if cargo_home:session.env['CARGO_HOME']=str(cargo_home.resolve(strict=True))
                output=session.capture(exe,args,expected=expected,timeout=seconds)
                session.finish()
            return output
        finally:save(out/(label+'.json'),row)
    try:
        run('build',cargo,['build','--manifest-path',str(source/'Cargo.toml'),'--locked','--offline',
            '--target',TARGET,'-j2','-p','harbor-dock-preview','--bin','HarborDock',
            '-p','harbor-update-installer','--bin','harbor-update-installer',
            '-p','harbor-desktop-icon-visibility','--bin','desktop-icons-manager',
            '-p','harbor-taskbar34-live','--bin','desktop49-taskbar',
            '-p','harbor-music-panel','--bin','harbor-music50',
            '-p','harbor-online-music','--bin','media47-probe',
            '-p','harbor-music-visuals','--bin','music50-visual-probe',
            '-p','harbor-music-playback','--bins'],seconds=1800)
        binaries=out/'target'/TARGET/'debug'
        need(run('version',binaries/'HarborDock.exe',['--version'])==[VERSION,''],'重建版本不符')
        helper=run('helper-usage',binaries/'harbor-update-installer.exe',['--help'],expected=1)
        need(helper==['','harbor-update-installer --apply REQUEST | --recover JOURNAL'],'助手入口不符')

        native_dir=out/'desktop49-native-data';native_dir.mkdir()
        native_output=run('desktop49-native',sys.executable,['-B','-X','utf8',str(source/'tools/desktop49-qa/batch_check.py'),
            '--exe',str(binaries/'HarborDock.exe')],seconds=180,env={
                'CARGO_TARGET_DIR':str(out/'target'/TARGET),'HARBOR_BATCH_STAGE_DIRECTORY':str(native_dir)})
        native=json.loads((native_dir/'desktop49-current-verified.json').read_bytes())
        need(not native_output[1] and native['passed'] and native['product_sha256']==sha(binaries/'HarborDock.exe')
             and sorted(r['assertions'] for r in native['binaries'])==[5,11],'下载源49原生复验不符')
        need(inventory(source)==files,'重建改写源码')
        output=out/'bin';output.mkdir()
        for name in ('HarborDock.exe','harbor-update-installer.exe','desktop-icons-manager.exe','desktop49-taskbar.exe'):shutil.copyfile(binaries/name,output/name)

        payload={n[len('crates/taskbar34-live/payload/2026.1/'):]:h for n,h in files.items() if n.startswith('crates/taskbar34-live/payload/2026.1/')}
        for n,h in payload.items():
            dest=output/'taskbar-core/2026.1'/n;dest.parent.mkdir(parents=True,exist_ok=True)
            shutil.copyfile(source/'crates/taskbar34-live/payload/2026.1'/n,dest)
            need(sha(dest)==h,'下载源taskbar载荷不符')
        save(out/'verified.json',dict(passed=True,version=VERSION,source_files=FILES,source_tree=TREE,
            zip_sha256=ZIP_SHA,binaries={n:sha(output/n) for n in ('HarborDock.exe','harbor-update-installer.exe','desktop-icons-manager.exe','desktop49-taskbar.exe')},
            source_preserved=True,target_directory=str(out/'target'),stages=stages,desktop49_native_assertions=16,
            taskbar_payload=payload,complete_deployment=True,release_qualification=False))
    except Exception:
        (out/'failure.local.txt').write_text(traceback.format_exc(),encoding='utf8');raise

if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('zip',type=Path);p.add_argument('new_output',type=Path)
    p.add_argument('--source-only',action='store_true');p.add_argument('--cargo-home',type=Path)
    a=p.parse_args();output=a.new_output.resolve();source=unpack(a.zip.resolve(strict=True),output)
    if not a.source_only:build(source,output,a.cargo_home)
